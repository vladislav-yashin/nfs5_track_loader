//! Material-state instrumentation.
//!
//! Which `setstate` id carries the blend decision for a track surface is the one
//! open question of the plan: the engine has 179 `setstate` sites and the id space
//! is the plug-in's own. This module turns one lap of material traffic into a
//! comparable summary - per id, how often it was written and what it was last set
//! to - so a reference lap on a retail circuit and the same lap on a custom track
//! can be diffed offline.
//!
//! The recorder is off by default and costs nothing when off: it exists only
//! behind `renderer.material_trace` in the configuration. It never allocates per call; ids
//! index a fixed table, and anything outside it is counted instead.
//!
//! The text form is the contract. `Snapshot::render` writes it, `Snapshot::parse`
//! reads it back, so a trace captured in the game can be committed as a fixture
//! and diffed by a test without a game process.
//!
//! The file is rewritten while a race runs - the render thread flushes it about
//! once a second, and on every page flip - so a session that ends without a clean
//! teardown still leaves its summary behind. A session boundary is an idle
//! stretch in the traffic, which is what the menu between two races looks like:
//! the game runs a retail circuit and a custom track in one process, so the file
//! holds one section per race, and compares either two sections of one file or two
//! files ([`analyse`]).
// The analyser half of the trace is what a lap comparison uses; the recorder is
// what runs in the game. Both stay here so the text form is checked by tests.
#![cfg_attr(not(test), allow(dead_code))]

use std::fmt::Write as _;

/// How many finished sessions the file keeps, oldest dropped first.
const MAX_SESSIONS: usize = 8;

/// Highest object/stage selector the plug-in uses in the high word of an id.
const MAX_STAGE: usize = 8;
/// Highest low-word id the plug-in uses.
const MAX_ID: usize = 0x1FF;

/// One id's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entry {
    pub sets: u32,
    /// Value of the last `setstate`.
    pub last_set: u32,
    pub gets: u32,
    /// Value the last `getstate` returned.
    pub last_get: u32,
}

/// Per-id summary of one lap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Which lap within the file this summary belongs to, counting from one.
    ///
    /// A file holds one section per race session, because the game runs both a
    /// retail circuit and a custom track in one process.
    pub session: u32,
    /// Total `setstate`/`getstate` calls seen.
    pub calls: u64,
    /// Calls whose id fell outside the table.
    pub out_of_range: u64,
    /// `(id, counters)` in ascending id order, empty entries omitted.
    pub ids: Vec<(u32, Entry)>,
}

impl Snapshot {
    /// Text form: one section header, then one line per id, ascending.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        let _ = writeln!(
            text,
            "material trace session={} calls={} out_of_range={}",
            self.session, self.calls, self.out_of_range
        );
        for (id, entry) in &self.ids {
            if entry.sets > 0 {
                let _ = writeln!(text, "id {id} set x{} last {}", entry.sets, entry.last_set);
            }
            if entry.gets > 0 {
                let _ = writeln!(text, "id {id} get x{} last {}", entry.gets, entry.last_get);
            }
        }
        text
    }

    /// Reads the first section of the text form back.
    ///
    /// A commit-able trace is the point: a fixture from a real lap is compared
    /// by the same analyser the game writes with.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        Self::parse_all(text).into_iter().next().unwrap_or_default()
    }

    /// Reads every section of the text form back, in file order.
    ///
    /// Lines the form does not recognise - the leading comment, a blank line -
    /// are skipped rather than rejected.
    #[must_use]
    pub fn parse_all(text: &str) -> Vec<Self> {
        let mut sections: Vec<Self> = Vec::new();
        let mut current: Option<Self> = None;
        let mut ids: Vec<(u32, Entry)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("material trace ") {
                if let Some(mut finished) = current.take() {
                    finished.ids = std::mem::take(&mut ids);
                    finished.ids.sort_unstable_by_key(|(id, _)| *id);
                    sections.push(finished);
                }
                let mut snapshot = Self::default();
                for field in rest.split_whitespace() {
                    let Some((key, value)) = field.split_once('=') else {
                        continue;
                    };
                    match key {
                        "session" => snapshot.session = value.parse().unwrap_or(0),
                        "calls" => snapshot.calls = value.parse().unwrap_or(0),
                        "out_of_range" => snapshot.out_of_range = value.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                current = Some(snapshot);
                continue;
            }
            let Some(rest) = line.strip_prefix("id ") else {
                continue;
            };
            // A form without a header still yields one section.
            current.get_or_insert_with(Self::default);
            let mut words = rest.split_whitespace();
            let (Some(id), Some(op)) = (words.next(), words.next()) else {
                continue;
            };
            let Ok(id) = id.parse::<u32>() else {
                continue;
            };
            let count = words
                .next()
                .and_then(|word| word.strip_prefix('x'))
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0);
            let value = if words.next() == Some("last") {
                words.next().and_then(|value| value.parse::<u32>().ok())
            } else {
                None
            };
            let Some(value) = value else {
                continue;
            };
            let entry = match ids.iter_mut().find(|(existing, _)| *existing == id) {
                Some((_, entry)) => entry,
                None => {
                    ids.push((id, Entry::default()));
                    &mut ids.last_mut().expect("just pushed").1
                }
            };
            match op {
                "set" => {
                    entry.sets = count;
                    entry.last_set = value;
                }
                "get" => {
                    entry.gets = count;
                    entry.last_get = value;
                }
                _ => {}
            }
        }
        if let Some(mut finished) = current {
            finished.ids = ids;
            finished.ids.sort_unstable_by_key(|(id, _)| *id);
            sections.push(finished);
        }
        sections
    }

    /// Ids that behave differently between two laps.
    #[must_use]
    pub fn diff(&self, other: &Self) -> Vec<Difference> {
        let mut differences = Vec::new();
        let mut ids: Vec<u32> = self.ids.iter().map(|(id, _)| *id).collect();
        for (id, _) in &other.ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        ids.sort_unstable();
        for id in ids {
            let first = self.entry(id);
            let second = other.entry(id);
            match (first, second) {
                (Some(first), Some(second)) => {
                    if first.last_set != second.last_set {
                        differences.push(Difference {
                            id,
                            kind: Kind::SetValue {
                                first: first.last_set,
                                second: second.last_set,
                            },
                        });
                    }
                    if first.last_get != second.last_get {
                        differences.push(Difference {
                            id,
                            kind: Kind::GetValue {
                                first: first.last_get,
                                second: second.last_get,
                            },
                        });
                    }
                }
                (Some(first), None) => differences.push(Difference {
                    id,
                    kind: Kind::OnlyFirst {
                        sets: first.sets,
                        gets: first.gets,
                    },
                }),
                (None, Some(second)) => differences.push(Difference {
                    id,
                    kind: Kind::OnlySecond {
                        sets: second.sets,
                        gets: second.gets,
                    },
                }),
                (None, None) => {}
            }
        }
        differences
    }

    fn entry(&self, id: u32) -> Option<&Entry> {
        self.ids
            .iter()
            .find(|(existing, _)| *existing == id)
            .map(|(_, entry)| entry)
    }
}

/// How one id differs between two laps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    SetValue { first: u32, second: u32 },
    GetValue { first: u32, second: u32 },
    OnlyFirst { sets: u32, gets: u32 },
    OnlySecond { sets: u32, gets: u32 },
}

/// One difference between two laps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Difference {
    pub id: u32,
    pub kind: Kind,
}

impl Difference {
    /// One log line.
    #[must_use]
    pub fn describe(&self) -> String {
        match self.kind {
            Kind::SetValue { first, second } => {
                format!("id {} set: {} then {}", self.id, first, second)
            }
            Kind::GetValue { first, second } => {
                format!("id {} get: {} then {}", self.id, first, second)
            }
            Kind::OnlyFirst { sets, gets } => {
                format!(
                    "id {} only in the first lap (set x{sets}, get x{gets})",
                    self.id
                )
            }
            Kind::OnlySecond { sets, gets } => format!(
                "id {} only in the second lap (set x{sets}, get x{gets})",
                self.id
            ),
        }
    }
}

/// Records material-state traffic, one section per race session.
///
/// The game runs both a retail circuit and a custom track in one process, so the
/// recorder keeps finished sessions and the one in progress apart. A session is
/// finished when the traffic goes idle - the menu between two races - which the
/// caller decides, because only the caller owns a clock.
#[derive(Clone)]
pub struct MaterialTrace {
    entries: Box<[Entry]>,
    calls: u64,
    out_of_range: u64,
    session: u32,
    finished: Vec<Snapshot>,
}

impl Default for MaterialTrace {
    fn default() -> Self {
        Self::new()
    }
}

impl MaterialTrace {
    /// An empty recorder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: vec![Entry::default(); MAX_STAGE * (MAX_ID + 1)].into_boxed_slice(),
            calls: 0,
            out_of_range: 0,
            session: 1,
            finished: Vec::new(),
        }
    }

    fn index(id: u32) -> Option<usize> {
        let stage = (id >> 16) as usize;
        let low = (id & 0xFFFF) as usize;
        if stage < MAX_STAGE && low <= MAX_ID {
            Some(stage * (MAX_ID + 1) + low)
        } else {
            None
        }
    }

    /// Records one `setstate(id, value)`.
    pub fn set(&mut self, id: u32, value: u32) {
        self.calls += 1;
        match Self::index(id).and_then(|index| self.entries.get_mut(index)) {
            Some(entry) => {
                entry.sets = entry.sets.saturating_add(1);
                entry.last_set = value;
            }
            None => self.out_of_range += 1,
        }
    }

    /// Records one `getstate(id)` and the value it returned.
    pub fn get(&mut self, id: u32, value: u32) {
        self.calls += 1;
        match Self::index(id).and_then(|index| self.entries.get_mut(index)) {
            Some(entry) => {
                entry.gets = entry.gets.saturating_add(1);
                entry.last_get = value;
            }
            None => self.out_of_range += 1,
        }
    }

    /// Total calls recorded.
    #[must_use]
    pub fn calls(&self) -> u64 {
        self.calls
    }

    /// The comparable summary.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let mut ids = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.sets == 0 && entry.gets == 0 {
                continue;
            }
            let stage = index / (MAX_ID + 1);
            let low = index % (MAX_ID + 1);
            ids.push(((stage as u32) << 16 | low as u32, *entry));
        }
        ids.sort_unstable_by_key(|(id, _)| *id);
        Snapshot {
            session: self.session,
            calls: self.calls,
            out_of_range: self.out_of_range,
            ids,
        }
    }

    /// Which session is being recorded, counting from one.
    #[must_use]
    pub fn session(&self) -> u32 {
        self.session
    }

    /// Closes the session in progress and starts the next one.
    ///
    /// Called when the traffic goes idle between two races, so that the file
    /// holds one section per race instead of one summary of both. A session with
    /// no traffic is not kept, so an idle stretch without a race does not add an
    /// empty section.
    pub fn finish_session(&mut self) {
        if self.calls == 0 {
            return;
        }
        let finished = self.snapshot();
        self.finished.push(finished);
        // A session per race means a long session at the menu could accumulate
        // sections without bound; the oldest goes first, and the file says so.
        while self.finished.len() > MAX_SESSIONS {
            self.finished.remove(0);
        }
        self.session = self.session.saturating_add(1);
        for entry in self.entries.iter_mut() {
            *entry = Entry::default();
        }
        self.calls = 0;
        self.out_of_range = 0;
    }

    /// Every section, the finished ones first and the one in progress last.
    ///
    /// The session in progress is included as soon as it has traffic, which is
    /// what makes the file readable while a race is still running.
    #[must_use]
    pub fn snapshots(&self) -> Vec<Snapshot> {
        let mut sections = self.finished.clone();
        if self.calls > 0 {
            sections.push(self.snapshot());
        }
        sections
    }

    /// The whole file: a comment, then one section per session.
    #[must_use]
    pub fn render_all(&self) -> String {
        let mut text = String::from(
            "; material state summary, written continuously while material_trace = true\n\
             ; one section per race session; copy this file out of the game directory and\n\
             ; compare two sections, or two files, with the lap analyser\n",
        );
        for section in self.snapshots() {
            text.push('\n');
            text.push_str(&section.render());
        }
        text
    }
}

/// Writes the summary text to `path`, replacing whatever was there.
///
/// # Errors
///
/// Returns the I/O error the write hit, which the caller reports instead of
/// letting it reach the renderer: a read-only game directory must cost the trace
/// and nothing else.
pub fn write_summary(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

/// Compares two sections, given either one file per lap or one file with both.
///
/// # Errors
///
/// Returns why there are not two sections to compare.
pub fn analyse(first: &str, second: Option<&str>) -> Result<Vec<Difference>, String> {
    let second = match second {
        Some(text) => Snapshot::parse(text),
        None => {
            let sections = Snapshot::parse_all(first);
            let mut sections = sections.into_iter();
            let Some(first_section) = sections.next() else {
                return Err("the file holds no material trace section".to_owned());
            };
            let Some(second_section) = sections.next() else {
                return Err(format!(
                    "the file holds one section (session {}); capture a second lap or pass \
                     a second file",
                    first_section.session
                ));
            };
            second_section
        }
    };
    Ok(Snapshot::parse(first).diff(&second))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for a retail circuit's lap, written by hand: the blend preset,
    /// alpha test and z-write ids are driven, and the second UV stage is selected.
    /// Not a capture; the real laps land under `.local/`.
    const RETAIL: &str = include_str!("fixtures/material-retail.txt");
    /// The same shape on a custom track: one extra material branch and a
    /// different blend enable. Also written by hand.
    const CUSTOM: &str = include_str!("fixtures/material-custom.txt");

    #[test]
    fn the_text_form_round_trips() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        trace.set(0x0A, 0);
        trace.get(0x0A, 1);
        trace.set(0x38, 1);
        let snapshot = trace.snapshot();
        let reparsed = Snapshot::parse(&snapshot.render());
        assert_eq!(reparsed.calls, snapshot.calls);
        assert_eq!(reparsed.ids, snapshot.ids);
    }

    #[test]
    fn entries_are_reported_in_ascending_id_order() {
        let mut trace = MaterialTrace::new();
        trace.set(0x194, 5);
        trace.set(0x0A, 2);
        trace.set(0x40, 7);
        let snapshot = trace.snapshot();
        let ids: Vec<u32> = snapshot.ids.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, vec![0x0A, 0x40, 0x194]);
    }

    #[test]
    fn the_last_value_and_the_count_are_kept_per_id() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        trace.set(0x0A, 0);
        trace.set(0x0A, 2);
        let snapshot = trace.snapshot();
        let (_, entry) = snapshot
            .ids
            .iter()
            .find(|(id, _)| *id == 0x0A)
            .expect("id 0x0A");
        assert_eq!(entry.sets, 3);
        assert_eq!(entry.last_set, 2);
        assert_eq!(entry.gets, 0);
    }

    #[test]
    fn the_high_word_selects_a_separate_stage() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 1);
        trace.set(0x0001_000A, 2);
        let snapshot = trace.snapshot();
        assert_eq!(snapshot.ids.len(), 2, "the staged id is its own entry");
        assert_eq!(snapshot.ids[1].0, 0x0001_000A);
    }

    #[test]
    fn an_id_outside_the_table_is_counted_rather_than_dropped() {
        let mut trace = MaterialTrace::new();
        trace.set(0xDEAD_BEEF, 1);
        trace.set(0x0A, 2);
        let snapshot = trace.snapshot();
        assert_eq!(snapshot.out_of_range, 1);
        assert_eq!(snapshot.calls, 2);
        assert_eq!(snapshot.ids.len(), 1);
    }

    #[test]
    fn an_empty_lap_renders_and_diffs_cleanly() {
        let empty = MaterialTrace::new().snapshot();
        assert!(empty.diff(&empty).is_empty());
        assert!(empty.render().contains("calls=0"));
        assert!(Snapshot::parse(&empty.render()).ids.is_empty());
    }

    #[test]
    fn the_two_committed_laps_differ_in_the_expected_places() {
        let retail = Snapshot::parse(RETAIL);
        let custom = Snapshot::parse(CUSTOM);
        assert!(
            retail.calls > 0 && custom.calls > 0,
            "the fixtures are populated"
        );

        let differences = retail.diff(&custom);
        let described: Vec<String> = differences.iter().map(Difference::describe).collect();
        assert!(
            described
                .iter()
                .any(|line| line.contains("id 10 set: 2 then 0")),
            "{described:?}"
        );
        assert!(
            described
                .iter()
                .any(|line| line.contains("id 56 only in the second lap")),
            "{described:?}"
        );
        assert!(
            described
                .iter()
                .any(|line| line.contains("id 20 only in the first lap")),
            "{described:?}"
        );
        // Both laps enable the alpha test the same way: no entry for it.
        assert!(
            !described.iter().any(|line| line.contains("id 36 ")),
            "a shared id must not be reported: {described:?}"
        );
    }

    #[test]
    fn a_lap_compared_with_itself_is_empty() {
        let retail = Snapshot::parse(RETAIL);
        assert!(retail.diff(&retail).is_empty());
    }

    #[test]
    fn a_difference_names_its_direction() {
        let first = MaterialTrace::new();
        let mut second = MaterialTrace::new();
        second.set(0x0A, 2);
        let differences = first.snapshot().diff(&second.snapshot());
        assert_eq!(
            differences,
            vec![Difference {
                id: 0x0A,
                kind: Kind::OnlySecond { sets: 1, gets: 0 }
            }]
        );
        assert!(differences[0].describe().contains("only in the second lap"));
    }

    #[test]
    fn unparsable_lines_are_ignored() {
        let snapshot = Snapshot::parse(
            "not a trace\nid nope set x1 last 2\nid 10 set x2 last 0\nid 10 broken\n",
        );
        assert_eq!(snapshot.ids.len(), 1);
        assert_eq!(snapshot.ids[0].0, 10);
    }

    #[test]
    fn a_session_boundary_keeps_both_laps_and_numbers_them() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        trace.set(0x26, 1);
        trace.finish_session();
        // The next race drives a different material branch.
        trace.set(0x0A, 0);
        trace.set(0x36, 1);

        let sections = trace.snapshots();
        assert_eq!(sections.len(), 2, "one section per race");
        assert_eq!(sections[0].session, 1);
        assert_eq!(sections[0].calls, 2);
        assert_eq!(sections[1].session, 2);
        assert_eq!(sections[1].calls, 2);
        // The blend enable differs between the two races.
        assert_eq!(sections[0].ids[0].1.last_set, 2);
        assert_eq!(sections[1].ids[0].1.last_set, 0);
    }

    #[test]
    fn an_idle_stretch_without_traffic_adds_no_empty_section() {
        let mut trace = MaterialTrace::new();
        trace.finish_session();
        trace.finish_session();
        assert!(trace.snapshots().is_empty());
        assert_eq!(
            trace.session(),
            1,
            "no race was recorded, so none was closed"
        );
    }

    #[test]
    fn the_file_holds_every_session_and_parses_back_to_them() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        trace.get(0x0A, 2);
        trace.finish_session();
        trace.set(0x0A, 0);
        let text = trace.render_all();
        assert!(text.contains("session=1"), "{text}");
        assert!(text.contains("session=2"), "{text}");
        let sections = Snapshot::parse_all(&text);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].session, 1);
        assert_eq!(sections[1].session, 2);
        // `parse` is the first section, which the two-lap fixtures rely on.
        assert_eq!(Snapshot::parse(&text).session, 1);
    }

    #[test]
    fn the_analyser_takes_one_file_with_both_laps_or_two_files() {
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        trace.finish_session();
        trace.set(0x0A, 0);
        let both = trace.render_all();

        let from_one_file = analyse(&both, None).expect("two sections in one file");
        let first = trace.snapshots()[0].render();
        let second = trace.snapshots()[1].render();
        let from_two_files = analyse(&first, Some(&second)).expect("one section per file");
        assert_eq!(from_one_file, from_two_files);
        assert!(
            from_one_file
                .iter()
                .any(|difference| difference.describe().contains("id 10 set: 2 then 0")),
            "{from_one_file:?}"
        );

        // One section alone is reported, not silently compared with itself.
        let error = analyse(&first, None).expect_err("a single lap cannot be diffed");
        assert!(error.contains("one section"), "{error}");
        assert!(analyse("", None).is_err());
    }

    #[test]
    fn the_summary_is_written_where_the_caller_asks() {
        let directory = std::env::temp_dir().join("nfs5-material-trace-test");
        std::fs::create_dir_all(&directory).expect("a temporary directory");
        let path = directory.join("summary.log");
        let mut trace = MaterialTrace::new();
        trace.set(0x0A, 2);
        write_summary(&path, &trace.render_all()).expect("the summary is written");
        let written = std::fs::read_to_string(&path).expect("the summary is readable");
        assert!(written.contains("session=1"), "{written}");
        assert_eq!(Snapshot::parse(&written).ids[0].1.last_set, 2);
        std::fs::remove_file(&path).expect("the summary is removed");
    }

    #[test]
    fn a_summary_that_cannot_be_written_is_an_error_not_a_panic() {
        let path = std::env::temp_dir()
            .join("nfs5-no-such-directory-for-tracing")
            .join("nested")
            .join("summary.log");
        assert!(write_summary(&path, "material trace session=1 calls=0\n").is_err());
    }
}
