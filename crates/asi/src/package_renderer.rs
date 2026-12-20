//! The package renderer and texture adapter share the same activation state.
use crate::config::{Config, DEFAULT_PLUGIN};

fn eligible(config: &Config, verified: bool, file_layer: bool) -> bool {
    verified
        && file_layer
        && config.enabled
        && config.accelerate_rendering
        && config.renderer_plugin.eq_ignore_ascii_case(DEFAULT_PLUGIN)
}

#[cfg(target_arch = "x86")]
static ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_arch = "x86")]
pub fn armed() -> bool {
    ARMED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(target_arch = "x86")]
pub fn install(config: &Config, verified: bool, file_layer: bool) {
    if !eligible(config, verified, file_layer) {
        crate::log::info("package renderer inactive: requires verified game, file layer and DX11");
        return;
    }
    #[cfg(target_env = "gnu")]
    {
        unsafe extern "C" {
            fn InstallPackageRenderer(diagnostics: i32, status: extern "C" fn(i32)) -> i32;
        }
        // Called once from InitializeASI, after the file layer owns the package paths.
        if unsafe { InstallPackageRenderer(i32::from(config.render_diagnostics), report_status) }
            == 1
        {
            ARMED.store(true, std::sync::atomic::Ordering::Release);
            crate::log::info("integrated package renderer armed");
            return;
        }
    }
    crate::log::warn("package renderer unavailable, retaining native rendering");
}

#[cfg(all(target_arch = "x86", target_env = "gnu"))]
extern "C" fn report_status(status: i32) {
    match status {
        1 => crate::log::warn(
            "package renderer failed during submission; restored native track rendering",
        ),
        2 => crate::log::warn("package geometry or textures rejected; using native rendering"),
        3 => crate::log::info(
            "package not supported by accelerated renderer; using native rendering",
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_requires_verified_game_file_layer_and_opt_in() {
        let enabled = Config::parse(
            "[renderer]\naccelerate_rendering = true\nrenderer_plugin = \"DX11Z.DLL\"\n",
        );
        assert!(eligible(&enabled, true, true));
        assert!(!eligible(&enabled, false, true));
        assert!(!eligible(&enabled, true, false));
        assert!(!eligible(&Config::default(), true, true));
        for text in [
            "[loader]\nenabled = false\n\n[renderer]\naccelerate_rendering = true\n",
            "[renderer]\naccelerate_rendering = true\nrenderer_plugin = \"dx7z.dll\"\n",
            "[renderer]\naccelerate_rendering = false\n",
        ] {
            let config = Config::parse(text);
            assert!(!eligible(&config, true, true));
        }
    }
}
