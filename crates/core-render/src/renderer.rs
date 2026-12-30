use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use wgpu::util::DeviceExt;

use crate::atlas::GlyphAtlas;
use crate::error::RenderError;
use crate::types::{AsciiUniforms, RenderConfig, RgbaFrame};

fn is_srgb_format(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb
    )
}

const FULLSCREEN_TRIANGLE_VS: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}
"#;

/// GPU renderer that maps an RGBA media texture to ASCII glyphs via WGSL.
pub struct AsciiRenderer {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    target_format: wgpu::TextureFormat,
    config: RenderConfig,
    width: u32,
    height: u32,
    glyph_count: usize,
    uniforms: AsciiUniforms,
    uniform_buffer: wgpu::Buffer,
    media_size: (u32, u32),
    media_texture: wgpu::Texture,
    media_view: wgpu::TextureView,
    atlas_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    bind_group: wgpu::BindGroup,
    vs_module: wgpu::ShaderModule,
    pipeline: wgpu::RenderPipeline,
    shader_path: PathBuf,
    shader_rx: mpsc::Receiver<notify::Result<notify::Event>>,
    _watcher: RecommendedWatcher,
}

impl AsciiRenderer {
    /// Creates a new `AsciiRenderer`, bakes the glyph atlas once, compiles the
    /// shader pipeline, and starts watching `config.shader_path` for hot-reload.
    pub fn new(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        target_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        config: RenderConfig,
    ) -> Result<Self, RenderError> {
        let width = width.max(1);
        let height = height.max(1);
        let shader_path = resolve_shader_path(&config.shader_path);

        let atlas = GlyphAtlas::from_config(&config)?;
        let glyph_count = atlas.glyph_count;

        let initial_size = (1, 1);
        let uniforms = AsciiUniforms::from_config(
            width,
            height,
            initial_size.0,
            initial_size.1,
            glyph_count,
            is_srgb_format(target_format),
            &config,
        );
        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ascii-uniforms"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let (atlas_texture, atlas_view) = upload_atlas(&device, &queue, &atlas);
        drop(atlas_texture);

        let (media_texture, media_view) =
            create_media_texture(&device, initial_size.0, initial_size.1);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &media_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 0, 0, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ascii-tex-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ascii-bind-group-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<AsciiUniforms>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ascii-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let bind_group = create_bind_group(
            &device,
            &bind_group_layout,
            &uniform_buffer,
            &media_view,
            &atlas_view,
            &sampler,
        );

        let vs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ascii-fullscreen-vs"),
            source: wgpu::ShaderSource::Wgsl(FULLSCREEN_TRIANGLE_VS.into()),
        });

        let pipeline = compile_pipeline_from_path(
            &device,
            &pipeline_layout,
            &vs_module,
            target_format,
            &shader_path,
        )?;

        let (shader_tx, shader_rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = shader_tx.send(res);
        })
        .map_err(|source| RenderError::ShaderWatch {
            path: shader_path.clone(),
            source,
        })?;

        let watch_target = shader_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.exists())
            .unwrap_or(&shader_path);
        watcher
            .watch(watch_target, RecursiveMode::NonRecursive)
            .map_err(|source| RenderError::ShaderWatch {
                path: watch_target.to_path_buf(),
                source,
            })?;

        Ok(Self {
            device,
            queue,
            target_format,
            config,
            width,
            height,
            glyph_count,
            uniforms,
            uniform_buffer,
            media_size: initial_size,
            media_texture,
            media_view,
            atlas_view,
            sampler,
            bind_group_layout,
            pipeline_layout,
            bind_group,
            vs_module,
            pipeline,
            shader_path,
            shader_rx,
            _watcher: watcher,
        })
    }

    /// Uploads a new RGBA frame to the GPU media texture.
    ///
    /// Recreates the GPU texture and bind group only when the frame dimensions change.
    pub fn update_media(&mut self, frame: &RgbaFrame) -> Result<(), RenderError> {
        if frame.width == 0 || frame.height == 0 {
            return Err(RenderError::InvalidFrame(
                "frame dimensions must be non-zero".to_string(),
            ));
        }
        let expected_len = (frame.width as usize)
            .checked_mul(frame.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| RenderError::InvalidFrame("frame byte size overflow".to_string()))?;
        if frame.data.len() != expected_len {
            return Err(RenderError::InvalidFrame(format!(
                "expected {} bytes for {}x{} RGBA frame, got {}",
                expected_len,
                frame.width,
                frame.height,
                frame.data.len()
            )));
        }

        if (frame.width, frame.height) != self.media_size {
            let (texture, view) = create_media_texture(&self.device, frame.width, frame.height);
            self.media_texture = texture;
            self.media_view = view;
            self.media_size = (frame.width, frame.height);
            self.uniforms.media_resolution = [frame.width as f32, frame.height as f32];
            self.queue
                .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&self.uniforms));
            self.bind_group = create_bind_group(
                &self.device,
                &self.bind_group_layout,
                &self.uniform_buffer,
                &self.media_view,
                &self.atlas_view,
                &self.sampler,
            );
        }

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.media_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &frame.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * frame.width),
                rows_per_image: Some(frame.height),
            },
            wgpu::Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
        );

        Ok(())
    }

    /// Updates output resolution in the GPU uniform buffer.
    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        self.uniforms = AsciiUniforms::from_config(
            self.width,
            self.height,
            self.media_size.0,
            self.media_size.1,
            self.glyph_count,
            is_srgb_format(self.target_format),
            &self.config,
        );
        self.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&self.uniforms));
    }

    /// Polls file-watcher events and hot-reloads the fragment shader if modified.
    ///
    /// Returns `true` if a valid updated pipeline was compiled and swapped in.
    pub fn poll_shader_reload(&mut self) -> bool {
        let mut needs_reload = false;
        while let Ok(event_res) = self.shader_rx.try_recv() {
            match event_res {
                Ok(event) => {
                    if is_relevant_event(&event, &self.shader_path) {
                        needs_reload = true;
                    }
                }
                Err(err) => {
                    log::warn!("shader watcher error: {err}");
                }
            }
        }

        if !needs_reload {
            return false;
        }

        match compile_pipeline_from_path(
            &self.device,
            &self.pipeline_layout,
            &self.vs_module,
            self.target_format,
            &self.shader_path,
        ) {
            Ok(new_pipeline) => {
                self.pipeline = new_pipeline;
                log::info!("reloaded shader '{}'", self.shader_path.display());
                true
            }
            Err(err) => {
                log::warn!(
                    "shader reload failed for '{}', keeping previous pipeline: {err}",
                    self.shader_path.display()
                );
                false
            }
        }
    }

    /// Renders a fullscreen ASCII pass into `view`.
    pub fn render(&self, view: &wgpu::TextureView) -> Result<(), RenderError> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ascii-render-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ascii-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }
}

fn upload_atlas(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    atlas: &GlyphAtlas,
) -> (wgpu::Texture, wgpu::TextureView) {
    let size = wgpu::Extent3d {
        width: atlas.width,
        height: atlas.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ascii-glyph-atlas"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &atlas.data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(atlas.width),
            rows_per_image: Some(atlas.height),
        },
        size,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn create_media_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ascii-media-texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buffer: &wgpu::Buffer,
    media_view: &wgpu::TextureView,
    atlas_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ascii-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(media_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(atlas_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn compile_pipeline_from_path(
    device: &wgpu::Device,
    pipeline_layout: &wgpu::PipelineLayout,
    vs_module: &wgpu::ShaderModule,
    target_format: wgpu::TextureFormat,
    shader_path: &Path,
) -> Result<wgpu::RenderPipeline, RenderError> {
    let source = fs::read_to_string(shader_path).map_err(|source| RenderError::ShaderIo {
        path: shader_path.to_path_buf(),
        source,
    })?;
    if source.trim().is_empty() {
        return Err(RenderError::ShaderValidation {
            path: shader_path.to_path_buf(),
            message: "shader file is empty".to_string(),
        });
    }

    let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ascii-fragment-shader"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ascii-render-pipeline"),
        layout: Some(pipeline_layout),
        vertex: wgpu::VertexState {
            module: vs_module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    if let Some(err) = pollster::block_on(error_scope.pop()) {
        return Err(RenderError::ShaderValidation {
            path: shader_path.to_path_buf(),
            message: err.to_string(),
        });
    }

    Ok(pipeline)
}

fn resolve_shader_path(path: &Path) -> PathBuf {
    if path.is_absolute() || path.exists() {
        return fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join(path);
            if candidate.exists() {
                return fs::canonicalize(&candidate).unwrap_or(candidate);
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join(path);
            if candidate.exists() {
                return fs::canonicalize(&candidate).unwrap_or(candidate);
            }
        }
    }

    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))
    }) {
        let candidate = data_home.join("ascii-wall").join(path);
        if candidate.exists() {
            return fs::canonicalize(&candidate).unwrap_or(candidate);
        }
    }

    path.to_path_buf()
}

fn is_relevant_event(event: &notify::Event, shader_path: &Path) -> bool {
    match event.kind {
        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Any => {}
        _ => return false,
    }

    let target_name = shader_path.file_name();
    event.paths.iter().any(|p| {
        if p == shader_path {
            return true;
        }
        if let (Some(a), Some(b)) = (p.file_name(), target_name) {
            if a == b {
                return true;
            }
        }
        false
    })
}
