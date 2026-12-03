Foxgraan-NVIDIA (experimental memory and shader build)
====================================================

This build backports changes from Foxhound v0.8.3 into the existing launcher. Close the original Foxhound before
the first run so its saves and pipeline book are settled.
The launcher copies local saves and compatible shader and pipeline records
into its own directory on first use. The driver warms up in the new folder.

A compatibility layer that runs one Xbox Series title on Windows.
No game files are included, and none will be: bring your own copy.

What you need
-------------
- Your own copy of the title (its folder with the .exe).
- Windows 11, 64-bit (Windows 10's Direct3D 12 lacks Shader Model 6.6; the
  program says so and stops), a DirectX 12 graphics card with current drivers.
- 32 GB of RAM (the tested run has 27 GB committed: keep the page file on), an
  SSD for the title's files.
- 12 GB of video memory for the Series X profile at 1440p. Less: choose the
  Series S profile ("1080p class").
- Only for DLSS: NVIDIA's Streamline SDK, downloaded by you from NVIDIA
  (github.com/NVIDIA-RTX/Streamline, a release .zip; its licence does not let
  it be shipped here).

Tested on one PC only: RTX 4070 SUPER 12 GB, Ryzen 7 7800X3D, 32 GB RAM,
Windows 11, 1440p, Series X profile, DLSS Quality.

Start
-----
1. Unpack the .zip anywhere. Keep Foxgraan-NVIDIA.exe and victory.exe together.
2. Start Foxgraan-NVIDIA.exe. Windows may warn about an unknown publisher (the
   programs are not signed): "More info" > "Run anyway". You can build both
   programs yourself from the source instead (see the repository's README).
3. First start: choose the folder that holds your copy of the title. This is
   asked once. A shortcut "Foxgraan-NVIDIA" is put on the desktop.
   "Cache folder" (optional): where the translated shaders and compiled
   pipelines are kept (several GB). The default is on drive C:; choose a
   folder on another drive if C: is short of room. They are made again
   there on the next start.
4. Choose your settings and press Play.
   "Recommended settings" (top right) checks this PC: graphics card and
   its memory, monitor resolution and refresh rate, RAM, processor threads
   and Windows' GPU scheduling. It shows what it found and what it would
   set, and sets it only if you agree. Measured on one PC (RTX 4070 SUPER
   12 GB, 1440p); for other hardware its choices are rules, not tests.
   - First time, and after an update of Foxhound: the title's shaders are
     translated behind a loading screen (2 to 5 minutes).
   - Every time: the launcher prewarms pipelines used in earlier runs. Allow the
     first warm-up after a new folder, build or driver to finish. The existing
     shader translations and catalogue are reused when compatible.
     If a warm-up worker exits before it starts a pipeline, it retries. A
     pipeline is marked bad only if a worker exits while compiling it.
   - Prepare cache runs those steps and returns to the launcher. It translates
     shaders from the game folder and warms any pipelines already recorded.
   - The first time you reach a scene, its pipelines are compiled while you
     play (short hitches). They are remembered; the next start compiles them
     ahead.
5. While playing, F1 opens the Picture, Display, Memory, Lighting and System settings.
   Each one says whether it takes effect "at once" or "after restart".
   With Full logging, F1 also shows the game FPS, frame preparation and
   readback times, pipelines being built, time with no work from the layer
   in the GPU queue, local VRAM usage and Windows commit headroom. After a
   DLSS pass it shows the mode, requested model and actual render/output sizes.
   "Controls", "Restart the game" and "Quit the game" are there too.

Controls
--------
A gamepad works. For keyboard and mouse, "Controls" in the launcher or the F1
menu gives every pad function two keys or mouse buttons and sets mouse look
(on/off, sensitivity, invert). Changes apply at once. Defaults: WASD move,
mouse or IJKL look, Enter or Space = A, Backspace = B, X = X, Y = Y,
Esc = Menu, Tab = View, Q/E = bumpers, right/left mouse button or Z/C =
left/right trigger, F or Shift = left stick press, H or middle button = right
stick press, arrow keys = d-pad.

Settings
--------
Graphics preset  Performance (Series S), Balanced and Quality (Series X),
                 or Hardware DXR (experimental). These set resolution, DLSS
                 mode and ray tracing, with frame generation off.
Resolution       1080p output uses Series S. 1440p and 4K use Series X.
                 The reduced 1440p option renders at 1080p with DLSS off.
DLSS             Off / DLAA / Quality / Balanced / Performance. Requires an
                 NVIDIA RTX card and the Streamline folder.
DLSS model       SDK default, automatic by active mode, or preset K, J, M
                 or L. Automatic requests M for Performance, L for Ultra
                 Performance and K otherwise. The runtime must support it.
Frame Generation RTX 40 or later, with DLSS. Experimental.
Ray tracing      Off or Hardware DXR 1.1 (experimental). Restart to change.
Display          Fullscreen (borderless) / borderless window / window.
VRAM limit       The most video memory the layer plans with. Auto = what
                 Windows reports for your card.
Texture loading  All detail loaded (12 GB or more) / detail on demand.
Texture pool     Optional reclaim of fragmented VRAM under budget pressure.
Buffer readback  Compare keeping large write-combined readbacks without DXR.
                 With DXR the layer keeps them in either case.
Lighting         Adjust the light estimate for dark areas, the fog and
                 (without DXR) reflections. Nearby lighting and Sky in
                 reflections expose the visual comparisons below.
Frame rate       The title's own 30 fps / a 60 fps target (experimental).
Pipeline waits   Use the layer's default or set a lower wait budget for
                 ordinary pipelines. Critical screen passes are unchanged.
Process priority Normal / above normal / high.
Further switches One NAME=value a line; see the repository's README.

RTX 5070 comparison
-------------------
Series X 1440p, DLSS Balanced, Frame Generation Off, the title's 30 FPS cap
and Full logging. Keep the previous priority and texture settings. Reuse the
same cache, let preparation finish and drive the same route for 30 minutes.
Keep prepare.log and the session log. Compare the frame-time percentiles,
the time spent preparing submissions and the appearance of streamed textures.
The memory snapshot runs with or without DLSS. It includes pool capacity,
reusable space and space waiting to be reused. These figures overlap with
other memory counters and should be compared separately.

DLSS Super Resolution now keeps a reserve against the actual local usage.
If repeated out-of-VRAM errors occur, the reserve grows in bounded steps
while eligible cold texture allocations retire. Successful evaluations
restore that reserve gradually. Recovery retires eligible local copies.
Shared copies made to keep textures visible are promoted only when actual
local usage leaves room for them and for DLSS. The log records the reserve,
reusable local pool space, texture bytes scheduled for retirement, and the
first successful evaluation after a failure streak. For comparison,
VICTORY_DLSS_SHED=0 restores the previous SR budgeting behavior.

Compare with the fb21d05 build using the same scene and settings. In the
submission log, compare the refresh time, refreshes known to copy nothing,
and refreshes sent to several threads. The new build filters unchanged ranges
before dispatch, including in the largest batches.

At 1440p on detected 12 GiB RTX 50 cards, new texture allocations are packed
into fuller blocks. VICTORY_POOL_PACK=0 restores first-fit allocation. On
32 GiB hosts, the two host texture pools retain at most two empty blocks each
when there is room and fewer under pressure. Live resources retain the same
retirement checks. Shader translations use a new cache fingerprint. Keep the
cache folder so the pipeline catalogue can drive the first warm-up.

For the vehicle geometry check, press F8 once with the hood visible, walk
straight towards the truck, then press F8 if it disappears. F8 marks the game
log and attempts to save a half-size screenshot under the marks folder. The
layer names unexpected pipeline drops around each mark. The same package
also fixes a class of skipped indirect mesh draws and links mesh and pixel
shaders that otherwise exceed the Direct3D 12 mesh output limit.

This build groups compatible copies across command lists, skips readbacks of
GPU read-only ranges with a sampled guard, and reclaims eligible empty texture
blocks near the DXGI budget. It adapts Cool Fox's landing batch sizing and
sort scratch reuse and fixes a race in unlocked write-fault handling.
SandBar's narrower mesh-stream view bounds and the partial texture mip clamp
are optional switches. This build keeps the previous texture queue defaults
after reports of corruption in Foxhound v0.8.3. For the main test leave
Further switches blank unless your installation needs an existing setting.
Hardware ray tracing is off by default. The Ray tracing setting enables
DXR 1.1 on compatible cards and pauses Frame Generation for that run.
It uses a separate shader-cache key and preparation stamp. The geometry refit
option updates compatible dynamic structures between full rebuilds. It is
experimental and can be compared with the regular DXR mode on the same save
and cache. Native DXR was adapted from VIctory-RTX; delayed geometry transforms
and crash tracing follow Darner #294 and #293.

Textures whose views are still being updated can use a neutral fallback for
supported compressed formats. The draw also keeps depth readable when it
tests and samples the same target (Mandy #2965).
DXGI non-local pressure and Windows RAM/commit reserves constrain new
speculative allocations. When both budgets are tight, streaming tries existing
VRAM blocks before deferring a texture. Decoration bakes also defer publishing
slots whose required texture failed to allocate.

Optional visual comparison on the same build: choose Lighting > Nearby lighting
to reduce stale light patches on nearby surfaces (VICTORY_AMBIENT_CLEAN=1).

Optional comparisons in Further switches, one per run:

- VICTORY_AMBIENT_MISS_DEPTH=frame: try the frame depth plane for the
  reflection estimate. Compare bright grain on glass and floors.
- VICTORY_RAYMISS_KEEP=1 (Lighting > Sky in reflections): restore sky fill for
  opaque reflection misses without ray tracing, for comparison with Darner #309.
- VICTORY_QUEUE_SNAPSHOT=1: scan a snapshot outside the texture queue lock.
  Optional after reports of corruption with the 0.8.3 streaming defaults.

- VICTORY_STREAM_BOUND=1: bound mesh root views against adjacent title
  textures. Check geometry and mirrored bytes if you enable it.
- VICTORY_PARTLY_CLAMP=1: prefer complete mip levels on partially streamed
  textures. Check for black textures and visible texture transitions.

- VICTORY_REFRESH_INDEX=0: visit each previously written page for a covered
  range, with the original checks. This is for comparing the same build.
- VICTORY_TEXTURE_COMPACT=1: experimentally drain lightly used VRAM blocks
  under over-budget pressure. Re-uploads can increase frame times.
- VICTORY_SHARED_PRESSURE=0: ignore the DXGI non-local pressure thresholds.
- VICTORY_WATCH_RESERVATIONS=0: use the earlier grouped write-watch fallback.
- VICTORY_SHARED_TEXTURE_PRESSURE=0: use the earlier admission and pressure
  budgets for comparison.
- VICTORY_FG_HEADROOM_MB=1280: reserve room for DLSS by admitting fewer
  textures near the Windows GPU budget. Compare FG interruptions and texture
  arrival.
- With native DXR, ordinary pipelines share a 16 ms wait budget per frame
  and may block once each. Pending draws resume when the workers finish.
  A first visit to a scene may temporarily omit geometry or effects.
  Screen passes keep their own budget. VICTORY_PIPELINE_WAIT_MS=500 restores
  the old repeating per-frame waits for comparison.
- VICTORY_AMBIENT_ALPHA_CLAMP=1: compare bright reflections on transparent
  surfaces in the same scene.

Where things are
----------------
Settings   %LOCALAPPDATA%\foxgraan-nvidia\launcher.ini
Marks      %LOCALAPPDATA%\foxgraan-nvidia\marks
Logs       %LOCALAPPDATA%\foxgraan-nvidia\logs   (attach the newest to a bug report)
Caches     %LOCALAPPDATA%\foxgraan-nvidia\cache   (shaders and pipelines; safe to delete)
Saves      %LOCALAPPDATA%\foxgraan-nvidia\data
Controls   %LOCALAPPDATA%\foxgraan-nvidia\controls.txt

Known problems are listed in the release notes and the repository's README.
