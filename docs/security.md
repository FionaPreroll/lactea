# Untrusted presets: limits and budgets

A preset is code: expressions evaluated every frame on the CPU and HLSL shaders compiled for the GPU. The library
crates are memory-safe Rust without `unsafe`, so a hostile preset cannot corrupt memory; what it can still try is to
exhaust a resource: the stack, the CPU, memory or the GPU. Each has a limit, and a preset that reaches one fails to
load or runs degraded, never takes the host down.

| Resource | Limit | Default | Where |
|---|---|---|---|
| Stack (shader translation) | nesting depth of parser recursion, syntax tree, macro arguments, `#if` | 64 levels | `lactea_hlsl::Options::max_depth` |
| Stack (expressions) | expression tree depth | 384 levels | `lactea_eel::Context::set_max_depth` |
| CPU (expressions) | `loop()` / `while()` iterations per frame, shared by a preset's code | 4,194,304 | `EngineConfig::loop_budget` |
| Memory (expressions) | `megabuf` / `gmegabuf` bytes per preset | 64 MiB | `EngineConfig::memory_budget` |
| GPU (shaders) | loop iterations per shader invocation, shared by its loops | 65,536 | `EngineConfig::shader_loop_budget` |
| Memory (images) | bytes one decode may allocate | JPEG 2 GiB, GIF 256 MiB, others 512 MiB | `decode_rgba_with_limit`, `decode_gif_with_limit`, `DirTextures::with_decode_limit` |

## How each limit was sized

The defaults come from measurements over projectM's Cream of the Crop collection (9,606 presets), so they reject
or cut nothing a real preset does:

- **Depth.** The deepest of its 15,602 shaders needs 21 levels, the deepest expression block 123 (ns-eel2 dialect;
  44 for projectm-eval's). The defaults are about three times that, and at the default every recursive shape
  translates or compiles and runs on a 1 MiB thread stack, the size of an Android background thread
  (`crates/lactea-hlsl/tests/limits.rs`, `crates/lactea-eel/tests/limits.rs`; unoptimised expression code needs
  4 MiB). A stack overflow aborts the process and cannot be caught, which is why these limits exist at all.
- **Loops.** MilkDrop caps one loop at 1,048,576 iterations but lets loops nest; two nested ones run 2^40. The
  busiest preset of the collection runs 14,396 iterations in one frame. A loop that finds the budget spent ends as
  if its count were reached, so the result stays deterministic; `Engine::expression_usage` reports the use, and a
  preset that hits a budget is logged once.
- **Expression memory.** Each of a preset's up to 50 expression contexts may hold 64 MiB of `megabuf`; the hungriest
  preset of the collection holds 8.5 MiB. Writes past the budget are dropped and read 0, as out-of-range indices do.
- **Shader loops.** Direct3D 9 guarantees a `ps_3_0` shader 65,535 executed instructions, so no shader that ran in
  MilkDrop 2 needs more loop iterations. Every emitted loop counts down a per-invocation private variable and
  breaks at 0. wgpu's own loop bounding only removes undefined behaviour (a 64-bit counter), and its GLES backend
  has none; a GPU hang ends in a lost device or a driver reset.

`None` turns a budget off (projectM's behaviour). A host that renders on weaker hardware lowers them; infrasonic's
Android app runs with a loop budget of 2^20, 32 MiB of expression memory and 4,096 shader loop iterations.

## What the limits do not cover

- The GPU driver still compiles the WGSL that naga validated and lowered; a driver bug triggered by valid shader
  code is outside the engine's reach.
- Rendering cost within the limits (a preset that is merely slow) is a curation question:
  `lactea-preset-check` measures load time, CPU time per frame and device time per frame for every preset of a
  collection, and `scripts/preset_bundle.py` keeps only the ones within a host's limits (see `presets/`).

## Preset bundles

`.github/workflows/presets.yml` builds a bundle for a tag `presets-v<N>`: the upstream collections at the commits in
`presets/sources.json`, every preset rendered on software Vulkan, the ones within the limits packed into
`lactea-presets-<N>.zip` with a manifest of SHA-256 sums, an index `lactea-presets.json` (version, URL, SHA-256 and
size of the archive) and build provenance (`gh attestation verify`). Building and rendering run with a read-only token;
only a second job, which runs nothing from the repository or the presets, may create the release. That keeps a write
token away from the build; it does not vouch for the bundle, which is what the build job made. A host reads the index from
`https://github.com/<repository>/releases/latest/download/lactea-presets.json` and verifies the archive and every file
in it before using them.
