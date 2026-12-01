# Example custom track package

This directory shows the layout of an installable circuit package. All resource files contain the
text `placeholder resource for the package contract example` and the circuit is **not playable**.

Check it with:

```text
cargo run -p nfs5-custom-tracks-cli -- check examples/CustomTracks
```

Install a real package by copying the directory to `CustomTracks/` inside the game installation
(the directory name is a convention; the manifest `id` is the identity).
