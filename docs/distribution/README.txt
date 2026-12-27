NFS5 Track Loader v0.1.0-beta.2 for Windows x86
================================================

Requirements
------------
Use Need for Speed Porsche Unleashed, USA PC v3.5. Install NFS5 Enhanced
first. Check that both required files are next to Porsche.exe before
installing Track Loader.

  nfs5_enhanced.asi  (NFS5 Enhanced)
  https://github.com/iArtorias/nfs5_enhanced/releases

  dinput.dll         (Ultimate ASI Loader, loads both ASI plugins)
  https://github.com/ThirteenAG/Ultimate-ASI-Loader/releases

These dependencies and playable tracks are distributed separately.
Keep the original Drivers\dx11z.dll for optional accelerated rendering.

Install or upgrade
------------------
1. Close the game. Back up your profile and existing loader settings.
2. Move nfs5_custom_tracks.asi and nfs5_external_track.asi out of the game
   directory if present. Keep only one copy of nfs5_track_loader.asi.
3. Copy nfs5_track_loader.asi next to Porsche.exe. Leave Enhanced in place.
4. For a new install, copy nfs5_track_loader.toml there too. If you already
   have a TOML file, keep it and compare it with the supplied defaults.
   Legacy INI files are ignored. Transfer your choices manually into the
   matching [loader] and [renderer] tables. Use true or false for switches.
5. Extract each schema 1 track package under CustomTracks next to Porsche.exe.
   Check the layout before launching the game.

   Porsche.exe
   dinput.dll
   nfs5_enhanced.asi
   nfs5_track_loader.asi
   nfs5_track_loader.toml
   CustomTracks\my_track\manifest.json
   CustomTracks\my_track\my_track.crp
   CustomTracks\my_track\...other package files...

6. Launch the game and check the circuit list. If a track is missing, read
   nfs5_track_loader.log beside Porsche.exe after the session. Check for an
   unsupported executable, missing resources, duplicate IDs or an extra
   directory level around manifest.json.

Optional settings
-----------------
Edit the supplied TOML and restart the game after each change.
The loader requests a 48 MiB arena and enables DX11 acceleration for eligible
packages by default. Existing configurations keep explicit values. To use
both defaults, set expanded_track_arena = true under [loader] and
accelerate_rendering = true under [renderer]. Set either to false to opt out.
Leave experimental diagnostics at their defaults for normal play.

Removal
-------
Close the game. Move the loader ASI and its TOML out of the game directory.
You can keep CustomTracks and your profile. Do not remove Enhanced or its driver.

Source and verification
-----------------------
VERSION.txt identifies the build. SHA256SUMS.txt lists the packaged files.
Extract source.zip to a short path and follow README.md to rebuild with
build.ps1. Cargo downloads locked dependencies on first use. The example
track files inside the source archive are placeholders for automated tests.
See LICENSE, THIRD-PARTY-NOTICES.md and licenses/ for distribution notices.
