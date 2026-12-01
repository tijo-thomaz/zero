use anyhow::{anyhow, Context, Result};
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::state::OrbState;

pub const ORB_WGSL: &str = include_str!("orb.wgsl");

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct OrbUniforms {
    pub time: f32,
    pub audio_level: f32,
    pub spin_speed: f32,
    pub pulse_rate: f32,
    pub primary_rgb: [f32; 3],
    pub _pad0: f32,
    pub accent_rgb: [f32; 3],
    pub state_id: f32,
}

impl Default for OrbUniforms {
    fn default() -> Self {
        let (p, a) = OrbState::Idle.palette();
        Self {
            time: 0.0,
            audio_level: 0.0,
            spin_speed: 0.55,
            pulse_rate: 1.8,
            primary_rgb: p,
            _pad0: 0.0,
            accent_rgb: a,
            state_id: 0.0,
        }
    }
}

pub struct OrbRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    // Smoothly interpolated visual parameters for cinematic state morphing
    cur_primary: [f32; 3],
    cur_accent: [f32; 3],
    cur_audio: f32,
    cur_spin: f32,
    cur_pulse: f32,
}

impl OrbRenderer {
    pub fn new(window: Arc<Window>) -> Result<Self> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        // Native Vulkan backend (runs cleanly on GTX 1650 Vulkan 1.3 with zero DX12 bloat).
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });

        let surface = instance
            .create_surface(window)
            .context("Failed to create wgpu surface for Zero Orb")?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| anyhow!("No compatible GPU adapter found for Zero Orb"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("zero-orb-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        ))
        .context("Failed to request wgpu device for Zero Orb")?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            caps.alpha_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("zero-orb-wgsl"),
            source: wgpu::ShaderSource::Wgsl(ORB_WGSL.into()),
        });

        let init_uniforms = OrbUniforms::default();
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("zero-orb-uniforms"),
            contents: bytemuck::bytes_of(&init_uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("zero-orb-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("zero-orb-bg"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("zero-orb-pipeline-layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("zero-orb-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let (p, a) = OrbState::Idle.palette();
        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniform_buf,
            bind_group,
            cur_primary: p,
            cur_accent: a,
            cur_audio: 0.0,
            cur_spin: 0.55,
            cur_pulse: 1.8,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn render(&mut self, time_secs: f32, target_state: OrbState, raw_audio: f32) -> Result<()> {
        let (tp, ta) = target_state.palette();
        let (target_spin, target_pulse) = match target_state {
            OrbState::Idle => (0.55, 1.6),
            OrbState::Listening => (1.85, 3.8),
            OrbState::ThinkingLocal => (2.6, 4.4),
            OrbState::ThinkingCloud => (3.5, 5.2),
            OrbState::AwaitingConfirm => (1.2, 7.5),
            OrbState::Speaking => (2.2, 4.0),
            OrbState::Muted => (0.15, 0.8),
        };

        // Smooth lerp so every state transition feels fluid and high-precision.
        let k = 0.14;
        for i in 0..3 {
            self.cur_primary[i] += (tp[i] - self.cur_primary[i]) * k;
            self.cur_accent[i] += (ta[i] - self.cur_accent[i]) * k;
        }
        self.cur_spin += (target_spin - self.cur_spin) * k;
        self.cur_pulse += (target_pulse - self.cur_pulse) * k;
        let audio_k = if raw_audio > self.cur_audio { 0.42 } else { 0.14 };
        self.cur_audio += (raw_audio.clamp(0.0, 1.0) - self.cur_audio) * audio_k;

        let uniforms = OrbUniforms {
            time: time_secs,
            audio_level: self.cur_audio,
            spin_speed: self.cur_spin,
            pulse_rate: self.cur_pulse,
            primary_rgb: self.cur_primary,
            _pad0: 0.0,
            accent_rgb: self.cur_accent,
            state_id: (target_state as u8) as f32,
        };
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Err(e) => return Err(anyhow!("Surface acquire error: {e}")),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("zero-orb-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("zero-orb-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}
