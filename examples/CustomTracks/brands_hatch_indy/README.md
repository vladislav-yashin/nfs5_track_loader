# Example custom track package

This directory shows the layout of an installable circuit package. The `.crp`, `.fsh`, `.edg`,
`.env`, `.map` and `.scn` files contain the text `placeholder resource for the package contract
example`, the two `.lsp` racing lines hold one header dword of `1` followed by zeroed points, and the
three `_sky` files are text placeholders for the optional sky group, so the directory has the shape of
a valid package. The circuit is **not playable**.

Check it with:

```text
cargo run -p nfs5-custom-tracks-cli -- check examples/CustomTracks
```

Install a real package by copying the directory to `CustomTracks/` inside the game installation
(the directory name is a convention; the manifest `id` is the identity).
