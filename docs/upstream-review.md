# NVIDIA fork review, 2026-12-03

The reference is Darner `v2026.12.02.02` (`fa84f7e`). The release asset's SHA-256 matches the executable supplied for this review. The game executable matches the Series X retail `1.0.2.1` BLAKE3 in `victory-game`. The PE reader found 587 imported entries from 68 DLLs. The loader's in-memory tests passed for both 1440p profiles and all five supported upscaler modes at 1440p and at stock output. Windows import binding and GPU behavior require the full game folder and a Windows session.

| Source | Finding and Foxgraan status |
| --- | --- |
| [Darner release](https://github.com/tyr0nsur/Darner/releases/tag/v2026.12.02.02) | The delayed BLAS transform fix was already adapted in Foxgraan. The F1 presets and mode-dependent DLSS selection are in `777732e`. |
| [Darner dispatch bindings](https://github.com/tyr0nsur/Darner/commit/585394abebde62a87b951b3f223dcb34b3a1955f) | Backported the check for a new D3D12 recording to Foxgraan's common binding path. Graphics and compute now invalidate the tracked bindings when the host list or its epoch changes. |
| [Darner warm workers](https://github.com/tyr0nsur/Darner/commit/a3d3e2d6f3e607a3ecc8ed2ae2423f13d470d17d) | Backported startup retries and attribution to an active pipeline. Unreadable pipeline journals now fail warm-up instead of reporting an empty catalogue. |
| [Darner ambient readiness](https://github.com/tyr0nsur/Darner/commit/a080db6bb6cdd40eec543224ee65ebd4a6bf8e81) | Candidate for incorrect startup lighting. It uses GPU-side readiness flags, so adapt it to Foxgraan's committed buffers and test the first frames in different queues before enabling it. |
| [Darner 4K DLAA](https://github.com/tyr0nsur/Darner/commit/41043b4) and [fresh TLAS](https://github.com/tyr0nsur/Darner/commit/3a7f6b9) | Compare the 4K allocations on 12 GiB cards and the optional TLAS strategy in separate runs. The TLAS change is experimental and trades allocations for isolation. |
| [Foxhound v0.8.3](https://github.com/readmet3xt-lab/foxhound/releases/tag/v0.8.3) and [subsequent launcher changes](https://github.com/readmet3xt-lab/foxhound/pull/439) | Existing Foxgraan backports cover selected v0.8.3 rendering and memory changes. The newer scrolling layout is relevant to small screens. The 1920x1200 option was removed pending a fix. |
| [Cool Fox v2026.12.02.01](https://github.com/DoubleGhosty/cool_fox/releases/tag/v2026.12.02.01) | Shared-GPU-memory pressure, static sampler ordering and opt-in texture compaction have corresponding code in Foxgraan. |
| [VIctory-RTX stage 3](https://github.com/aleksesipenko/VIctory-RTX/commit/9473dbdd8fd70b484e634e3b06cfff2845d3dae9) | This is the upstream basis already used for Foxgraan's native DXR route. |

For a controlled comparison on the RTX 5070, start with the same save and route, Series X at 1440p, DLSS Balanced, frame generation off and the game's 30 FPS setting. Let the cache warm on each build first. Record the F1 stats and full session logs. Run hardware DXR separately and watch shadow stability, frame times and local VRAM pressure.
