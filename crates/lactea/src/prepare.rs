//! Preset loads prepared ahead of time: the part of [`Engine::load_preset`] that depends only on the preset and the
//! engine's settings, which is most of a load on a slow device, and the pipelines of the soft cut between presets.

use crate::cache::ShaderCache;
use crate::engine::{ShaderSettings, build_shaders};
use crate::{Compat, Engine, PresetReport, ShaderOverride, compat_for_preset};
use lactea_abi::PassKind;
use lactea_preset::{Flavor, Preset};
use lactea_render::{ShaderPassBuilder, TransitionBlender};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Prepares presets for the [`Engine`] it came from ([`Engine::preparer`]), on any thread: it picks the
/// compatibility mode, translates the preset's shaders and builds their render pipelines, and keeps the results in
/// caches it shares with the engine. A later [`Engine::load_preset`] of the same bytes finds them there and is left
/// with the parts that need the engine (the expression code, its init code, textures). The load's outcome is the same
/// whether the preset was prepared or not.
///
/// It prepares with the engine's settings when it was made: a shader override set later
/// ([`Engine::set_shader_override`]) is not seen, and the load then does that work itself.
#[derive(Clone)]
pub struct Preparer {
    shaders: Arc<Mutex<ShaderCache>>,
    passes: ShaderPassBuilder,
    auto_compat: bool,
    compat: Compat,
    overrides: HashMap<u64, ShaderOverride>,
    loop_budget: Option<u32>,
    blender: Arc<OnceLock<TransitionBlender>>,
    device: wgpu::Device,
    output_format: wgpu::TextureFormat,
}

impl Preparer {
    pub(crate) fn new(
        engine: &Engine,
        shaders: &Arc<Mutex<ShaderCache>>,
        blender: &Arc<OnceLock<TransitionBlender>>,
        device: &wgpu::Device,
    ) -> Self {
        let cfg = engine.config();
        Preparer {
            shaders: Arc::clone(shaders),
            passes: engine.renderer().pass_builder(),
            device: device.clone(),
            auto_compat: cfg.auto_compat,
            compat: cfg.compat,
            overrides: cfg.shader_overrides.clone(),
            loop_budget: cfg.shader_loop_budget,
            blender: Arc::clone(blender),
            output_format: cfg.output_format,
        }
    }

    /// Build the pipelines of the soft cut between two presets ([`crate::Transition::Soft`]), unless they are built
    /// already. Otherwise the first soft cut builds them in its first frame, a stall of up to a second on some drivers
    /// (Metal).
    pub fn prepare_transitions(&self) {
        self.blender
            .get_or_init(|| TransitionBlender::new(&self.device, self.output_format));
    }

    /// Prepare the load of preset `bytes`. A preset that does not parse or whose shaders fail is prepared as far as
    /// it goes: its load reports the problem.
    pub fn prepare(&self, bytes: &[u8]) {
        let compat = if self.auto_compat {
            compat_for_preset(bytes)
        } else {
            self.compat
        };
        // auto mode loads a preset again under MilkDrop 2 when one of its shaders fails under projectM
        if !self.prepare_in(bytes, compat) && self.auto_compat && compat == Compat::ProjectM {
            self.prepare_in(bytes, Compat::MilkDrop2);
        }
    }

    /// Prepare the load in mode `compat`; whether all of its shaders work.
    fn prepare_in(&self, bytes: &[u8], compat: Compat) -> bool {
        let flavor = if compat.md2_family() {
            Flavor::Md2
        } else {
            Flavor::ProjectM
        };
        let Ok(preset) = Preset::parse_with(bytes, flavor) else {
            return true;
        };
        let settings = ShaderSettings {
            cache: &self.shaders,
            compat,
            overrides: &self.overrides,
            loop_budget: self.loop_budget,
        };
        let mut report = PresetReport::default();
        let (warp, comp) = build_shaders(&settings, &preset, &mut report);
        let mut works = report.shader_fallbacks.is_empty();
        for (kind, shader) in [(PassKind::Warp, warp), (PassKind::Comp, comp)] {
            if let Some(shader) = shader {
                works &= self.passes.prepare(compat, kind, &shader).is_ok();
            }
        }
        works
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineConfig, FrameClock, Transition};

    /// A projectM preset with a warp and a composite shader and per-frame code.
    fn preset(red: f32) -> String {
        format!(
            "MILKDROP_PRESET_VERSION=201\nPSVERSION=2\nPSVERSION_WARP=2\nPSVERSION_COMP=2\nfDecay=0.98\nzoom=1.02\n\
             per_frame_1=rot = 0.1 * sin(time);\n\
             warp_1=`shader_body\nwarp_2=`{{\nwarp_3=`  ret = tex2D(sampler_main, uv).xyz * 0.9 + float3({red}, 0.1, 0.2) * 0.1;\nwarp_4=`}}\n\
             comp_1=`shader_body\ncomp_2=`{{\ncomp_3=`  ret = tex2D(sampler_main, uv).xyz + 0.05 * GetBlur1(uv);\ncomp_4=`}}\n"
        )
    }

    /// MilkDrop 3 by its expression variable `q40`, which auto mode loads in that mode.
    fn md3_preset() -> String {
        preset(0.7).replace("per_frame_1=", "per_frame_2=q40 = 1;\nper_frame_1=")
    }

    const W: u32 = 64;
    const H: u32 = 48;

    fn engine(device: &wgpu::Device, queue: &wgpu::Queue) -> Engine {
        let cfg = EngineConfig {
            width: W,
            height: H,
            mesh: [16, 12],
            seed: 3,
            auto_compat: true,
            ..EngineConfig::default()
        };
        Engine::new(device, queue, cfg).unwrap()
    }

    /// Load the presets one after another with a blend, and the last frame of each.
    fn play(
        engine: &mut Engine,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        presets: &[String],
        prepare: bool,
    ) -> Vec<Vec<u8>> {
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut frame = 0;
        let mut frames = Vec::new();
        for p in presets {
            if prepare {
                let preparer = engine.preparer();
                let bytes = p.clone().into_bytes();
                std::thread::spawn(move || {
                    preparer.prepare_transitions();
                    preparer.prepare(&bytes)
                })
                .join()
                .unwrap();
            }
            engine
                .load_preset(p.as_bytes(), "p", Transition::Soft { seconds: 0.2 })
                .unwrap();
            for _ in 0..20 {
                let mut enc = device.create_command_encoder(&Default::default());
                let time = f64::from(frame) / 60.0;
                engine.render(&mut enc, &view, FrameClock { time, frame });
                queue.submit(Some(enc.finish()));
                frame += 1;
            }
            frames.push(lactea_testutil::read_rgba8(device, queue, &target, W, H));
        }
        frames
    }

    #[test]
    fn a_prepared_load_finds_the_shaders_translated_and_renders_the_same() {
        let (device, queue) = lactea_testutil::gpu_or_skip!();
        let presets = [preset(0.9), md3_preset(), preset(0.2), preset(0.9)];

        let mut prepared = engine(&device, &queue);
        let preparer = prepared.preparer();
        preparer.prepare(presets[2].as_bytes());
        let translated = preparer.shaders.lock().unwrap().len();
        assert_eq!(translated, 2, "warp and composite shader");
        prepared
            .load_preset(presets[2].as_bytes(), "p", Transition::Cut)
            .unwrap();
        assert_eq!(
            preparer.shaders.lock().unwrap().len(),
            translated,
            "the load translated nothing anew"
        );

        let mut prepared = engine(&device, &queue);
        let mut plain = engine(&device, &queue);
        assert_eq!(
            play(&mut prepared, &device, &queue, &presets, true),
            play(&mut plain, &device, &queue, &presets, false)
        );
    }

    #[test]
    fn a_soft_cut_uses_the_transitions_prepared_ahead() {
        let (device, queue) = lactea_testutil::gpu_or_skip!();
        let mut engine = engine(&device, &queue);
        let preparer = engine.preparer();
        assert!(preparer.blender.get().is_none(), "built only when asked");
        let ahead = preparer.clone();
        std::thread::spawn(move || ahead.prepare_transitions())
            .join()
            .unwrap();
        let built = preparer.blender.get().map(std::ptr::from_ref);
        assert!(built.is_some());
        play(
            &mut engine,
            &device,
            &queue,
            &[preset(0.9), preset(0.2)],
            false,
        );
        assert_eq!(
            preparer.blender.get().map(std::ptr::from_ref),
            built,
            "the soft cut drew with the transitions prepared, not built anew"
        );
    }
}
