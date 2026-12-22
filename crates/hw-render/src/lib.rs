//! Render de Heavyweight: Metal directo + Core Text.
//!
//! La UI arma una [`Scene`] (capas de rects y glifos instanciados) y el
//! [`Renderer`] la dibuja con 3 draw calls por capa. No hay render continuo:
//! solo se dibuja cuando la UI lo pide.

mod text;

use std::ffi::c_void;
use std::ptr::NonNull;

use bytemuck::{Pod, Zeroable};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::NSView;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandBufferStatus,
    MTLCommandEncoder, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable,
    MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion,
    MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResourceOptions, MTLSize, MTLStorageMode, MTLStoreAction,
    MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

pub use text::{CellMetrics, FontConfig, FontStyle, Glyph, TextSystem, monospaced_families};

const SHADERS: &str = include_str!("../../../assets/shaders.metal");

/// Color RGBA8 empaquetado (r en el byte bajo), como `unpack_unorm4x8_to_float`.
pub type Rgba = u32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct RectInstance {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub color: Rgba,
    pub border_color: Rgba,
    pub radius: f32,
    pub border: f32,
    /// Forma SDF (dx, dy, w, h) relativa al quad; `w == 0` usa el quad.
    pub sdf: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct GlyphInstance {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv: [u16; 4],
    pub color: Rgba,
    pub flags: u32,
}

#[derive(Default)]
pub struct Layer {
    pub rects: Vec<RectInstance>,
    pub glyphs: Vec<GlyphInstance>,
    pub color_glyphs: Vec<GlyphInstance>,
}

impl Layer {
    pub fn clear(&mut self) {
        self.rects.clear();
        self.glyphs.clear();
        self.color_glyphs.clear();
    }

    pub fn extend(&mut self, other: &Layer) {
        self.rects.extend_from_slice(&other.rects);
        self.glyphs.extend_from_slice(&other.glyphs);
        self.color_glyphs.extend_from_slice(&other.color_glyphs);
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if w > 0.0 && h > 0.0 && color >> 24 != 0 {
            self.rects.push(RectInstance {
                pos: [x, y],
                size: [w, h],
                color,
                ..Default::default()
            });
        }
    }

    pub fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba) {
        if w > 0.0 && h > 0.0 {
            self.rects.push(RectInstance {
                pos: [x, y],
                size: [w, h],
                color,
                radius,
                ..Default::default()
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bordered(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Rgba,
        border: f32,
        border_color: Rgba,
    ) {
        if w > 0.0 && h > 0.0 {
            self.rects.push(RectInstance {
                pos: [x, y],
                size: [w, h],
                color: fill,
                border_color,
                radius,
                border,
                sdf: [0.0; 4],
            });
        }
    }

    /// Dibuja solo la parte de un borde redondeado (`shape`, absoluto) que cae dentro del quad.
    #[allow(clippy::too_many_arguments)]
    pub fn clipped_border(
        &mut self,
        quad: [f32; 4],
        shape: [f32; 4],
        radius: f32,
        border: f32,
        color: Rgba,
    ) {
        if quad[2] > 0.0 && quad[3] > 0.0 {
            self.rects.push(RectInstance {
                pos: [quad[0], quad[1]],
                size: [quad[2], quad[3]],
                color: 0,
                border_color: color,
                radius,
                border,
                sdf: [shape[0] - quad[0], shape[1] - quad[1], shape[2], shape[3]],
            });
        }
    }

    /// Coloca un glifo con la pluma en (`x`, `baseline`).
    pub fn glyph(&mut self, g: &Glyph, x: f32, baseline: f32, color: Rgba) {
        if g.is_empty() {
            return;
        }
        let inst = GlyphInstance {
            pos: [(x + g.left).round(), (baseline - g.top).round()],
            size: [g.uv[2] as f32, g.uv[3] as f32],
            uv: g.uv,
            color,
            flags: g.color as u32,
        };
        if g.color {
            self.color_glyphs.push(inst)
        } else {
            self.glyphs.push(inst)
        }
    }

    /// Escribe texto de UI; devuelve el ancho. Corta con "…" si supera `max_w`.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        ts: &mut TextSystem,
        s: &str,
        x: f32,
        baseline: f32,
        style: FontStyle,
        color: Rgba,
        max_w: f32,
    ) -> f32 {
        let total = ts.measure(s, style);
        let mut pen = x;
        if total > max_w {
            let ellipsis_w = ts.measure("…", style);
            let budget = (max_w - ellipsis_w).max(0.0);
            let mut used = 0.0;
            let mut cut = 0;
            for (idx, ch) in s.char_indices() {
                let Some(g) = ts.glyph(ch, style) else {
                    continue;
                };
                if used + g.advance > budget {
                    break;
                }
                used += g.advance;
                cut = idx + ch.len_utf8();
            }
            for ch in s[..cut].trim_end().chars() {
                if let Some(g) = ts.glyph(ch, style) {
                    self.glyph(&g, pen, baseline, color);
                    pen += g.advance;
                }
            }
            if let Some(e) = ts.glyph('…', style) {
                self.glyph(&e, pen, baseline, color);
                pen += e.advance;
            }
            return pen - x;
        }
        for ch in s.chars() {
            let Some(g) = ts.glyph(ch, style) else {
                continue;
            };
            self.glyph(&g, pen, baseline, color);
            pen += g.advance;
        }
        pen - x
    }
}

/// Escena completa: capas en orden de dibujo.
#[derive(Default)]
pub struct Scene {
    pub layers: Vec<Layer>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
}

struct FrameSlot {
    buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    capacity: usize,
    in_flight: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

pub struct Renderer {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    layer: Retained<CAMetalLayer>,
    rect_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    glyph_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    color_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    slots: [FrameSlot; 2],
    frame: usize,
    width: f32,
    height: f32,
    staging: Vec<u8>,
    ranges: Vec<(usize, usize, usize, usize, usize, usize)>,
    pub text: TextSystem,
}

impl Renderer {
    /// # Safety
    /// `ns_view` debe ser un `NSView` válido que viva más que el renderer.
    pub unsafe fn new(
        ns_view: NonNull<c_void>,
        width: u32,
        height: u32,
        fonts: FontConfig,
    ) -> Result<Self, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no hay dispositivo Metal")?;
        let queue = device
            .newCommandQueue()
            .ok_or("no se pudo crear la cola de comandos")?;

        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setMaximumDrawableCount(2);
        layer.setDisplaySyncEnabled(true);
        layer.setAllowsNextDrawableTimeout(true);
        layer.setOpaque(true);
        layer.setContentsScale(fonts.scale as f64);
        layer.setDrawableSize(CGSize::new(width.max(1) as f64, height.max(1) as f64));
        let view: &NSView = unsafe { ns_view.cast::<NSView>().as_ref() };
        view.setWantsLayer(true);
        view.setLayer(Some(&layer));

        let t0 = std::time::Instant::now();
        let source = NSString::from_str(SHADERS);
        let library = device
            .newLibraryWithSource_options_error(&source, None)
            .map_err(|e| format!("shaders: {}", e.localizedDescription()))?;
        let func = |name: &str| {
            library
                .newFunctionWithName(&NSString::from_str(name))
                .ok_or_else(|| format!("falta la función {name}"))
        };
        let make = |vs: &str, fs: &str| -> Result<_, String> {
            let desc = MTLRenderPipelineDescriptor::new();
            let (v, f) = (func(vs)?, func(fs)?);
            desc.setVertexFunction(Some(&v));
            desc.setFragmentFunction(Some(&f));
            let att = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            att.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            att.setBlendingEnabled(true);
            att.setSourceRGBBlendFactor(MTLBlendFactor::One);
            att.setSourceAlphaBlendFactor(MTLBlendFactor::One);
            att.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            att.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            device
                .newRenderPipelineStateWithDescriptor_error(&desc)
                .map_err(|e| format!("pipeline {fs}: {}", e.localizedDescription()))
        };
        let rect_pipeline = make("rect_vs", "rect_fs")?;
        let glyph_pipeline = make("glyph_vs", "glyph_fs")?;
        let color_pipeline = make("glyph_vs", "color_glyph_fs")?;

        log::debug!("shaders + pipelines: {:?}", t0.elapsed());
        let t1 = std::time::Instant::now();
        let text = TextSystem::new(device.clone(), queue.clone(), fonts);
        log::debug!("fuentes: {:?}", t1.elapsed());
        let slot = || FrameSlot {
            buffer: None,
            capacity: 0,
            in_flight: None,
        };
        Ok(Self {
            device,
            queue,
            layer,
            rect_pipeline,
            glyph_pipeline,
            color_pipeline,
            slots: [slot(), slot()],
            frame: 0,
            width: width as f32,
            height: height as f32,
            staging: Vec::new(),
            ranges: Vec::new(),
            text,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.width = width.max(1) as f32;
        self.height = height.max(1) as f32;
        self.layer.setContentsScale(scale as f64);
        self.layer
            .setDrawableSize(CGSize::new(self.width as f64, self.height as f64));
        if (self.text.config.scale - scale).abs() > f32::EPSILON {
            let mut cfg = self.text.config.clone();
            cfg.scale = scale;
            self.text.set_config(cfg);
        }
    }

    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// Dibuja la escena. Devuelve `false` si no hubo drawable disponible.
    pub fn render(&mut self, scene: &Scene, clear: [f32; 4]) -> bool {
        // Pool propio por frame: drawable, command buffer, encoder y descriptor
        // se liberan al terminar el frame y no cuando AppKit vacía su pool.
        objc2::rc::autoreleasepool(|_| self.render_inner(scene, clear))
    }

    fn render_inner(&mut self, scene: &Scene, clear: [f32; 4]) -> bool {
        let slot_idx = self.prepare(scene);
        let Some(drawable) = self.layer.nextDrawable() else {
            return false;
        };
        let target = drawable.texture();
        let Some(cb) = self.encode(slot_idx, scene, clear, &target) else {
            return false;
        };
        let drawable: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
        cb.presentDrawable(drawable);
        cb.commit();
        self.slots[slot_idx].in_flight = Some(cb);
        true
    }

    /// Renderiza fuera de pantalla y devuelve (ancho, alto, píxeles RGBA).
    /// Solo para depuración y tests visuales.
    pub fn snapshot(&mut self, scene: &Scene, clear: [f32; 4]) -> Option<(usize, usize, Vec<u8>)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let tex = unsafe {
            let desc =
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MTLPixelFormat::BGRA8Unorm,
                    w,
                    h,
                    false,
                );
            desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            desc.setStorageMode(MTLStorageMode::Shared);
            self.device.newTextureWithDescriptor(&desc)?
        };
        let slot_idx = self.prepare(scene);
        let cb = self.encode(slot_idx, scene, clear, &tex)?;
        cb.commit();
        cb.waitUntilCompleted();
        let mut px = vec![0u8; w * h * 4];
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width: w as _,
                height: h as _,
                depth: 1,
            },
        };
        unsafe {
            tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(px.as_mut_ptr().cast()).unwrap(),
                w * 4,
                region,
                0,
            );
        }
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // BGRA → RGBA
        }
        Some((w, h, px))
    }

    /// Espera el slot, empaqueta las instancias y las copia al buffer de GPU.
    fn prepare(&mut self, scene: &Scene) -> usize {
        let slot_idx = self.frame % 2;
        self.frame = self.frame.wrapping_add(1);

        // Esperar a que la GPU libere este slot (casi nunca bloquea: no hay render continuo).
        if let Some(cb) = self.slots[slot_idx].in_flight.take() {
            let st = cb.status();
            if st != MTLCommandBufferStatus::Completed && st != MTLCommandBufferStatus::Error {
                cb.waitUntilCompleted();
            }
        }

        let bytes = &mut self.staging;
        bytes.clear();
        self.ranges.clear();
        for l in &scene.layers {
            let r0 = bytes.len();
            bytes.extend_from_slice(bytemuck::cast_slice(&l.rects));
            align(bytes);
            let g0 = bytes.len();
            bytes.extend_from_slice(bytemuck::cast_slice(&l.glyphs));
            align(bytes);
            let c0 = bytes.len();
            bytes.extend_from_slice(bytemuck::cast_slice(&l.color_glyphs));
            align(bytes);
            self.ranges.push((
                r0,
                l.rects.len(),
                g0,
                l.glyphs.len(),
                c0,
                l.color_glyphs.len(),
            ));
        }
        let slot = &mut self.slots[slot_idx];
        if !bytes.is_empty() && slot.capacity < bytes.len() {
            let cap = bytes.len().next_power_of_two().max(64 * 1024);
            slot.buffer = self.device.newBufferWithLength_options(
                cap,
                MTLResourceOptions::StorageModeShared
                    | MTLResourceOptions::CPUCacheModeWriteCombined,
            );
            slot.capacity = if slot.buffer.is_some() { cap } else { 0 };
        }
        if let Some(buf) = &slot.buffer
            && !bytes.is_empty()
        {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    buf.contents().as_ptr().cast::<u8>(),
                    bytes.len(),
                )
            };
        }
        slot_idx
    }

    fn encode(
        &self,
        slot_idx: usize,
        _scene: &Scene,
        clear: [f32; 4],
        target: &ProtocolObject<dyn MTLTexture>,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let cb = self.queue.commandBuffer()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        att.setTexture(Some(target));
        att.setLoadAction(MTLLoadAction::Clear);
        att.setStoreAction(MTLStoreAction::Store);
        att.setClearColor(MTLClearColor {
            red: clear[0] as f64,
            green: clear[1] as f64,
            blue: clear[2] as f64,
            alpha: clear[3] as f64,
        });
        let enc = cb.renderCommandEncoderWithDescriptor(&pass)?;
        let uniforms = Uniforms {
            viewport: [self.width, self.height],
        };
        let ub = NonNull::from(&uniforms).cast::<c_void>();
        let usz = std::mem::size_of::<Uniforms>();

        if let Some(buf) = &self.slots[slot_idx].buffer {
            unsafe {
                enc.setVertexBytes_length_atIndex(ub, usz, 1);
            }
            for &(r0, rn, g0, gn, c0, cn) in &self.ranges {
                unsafe {
                    if rn > 0 {
                        enc.setRenderPipelineState(&self.rect_pipeline);
                        enc.setVertexBuffer_offset_atIndex(Some(buf), r0, 0);
                        enc.drawPrimitives_vertexStart_vertexCount_instanceCount(
                            MTLPrimitiveType::TriangleStrip,
                            0,
                            4,
                            rn,
                        );
                    }
                    if gn > 0 {
                        enc.setRenderPipelineState(&self.glyph_pipeline);
                        enc.setVertexBuffer_offset_atIndex(Some(buf), g0, 0);
                        enc.setFragmentTexture_atIndex(Some(self.text.mono_texture()), 0);
                        enc.drawPrimitives_vertexStart_vertexCount_instanceCount(
                            MTLPrimitiveType::TriangleStrip,
                            0,
                            4,
                            gn,
                        );
                    }
                    if cn > 0
                        && let Some(tex) = self.text.color_texture()
                    {
                        enc.setRenderPipelineState(&self.color_pipeline);
                        enc.setVertexBuffer_offset_atIndex(Some(buf), c0, 0);
                        enc.setFragmentTexture_atIndex(Some(tex), 0);
                        enc.drawPrimitives_vertexStart_vertexCount_instanceCount(
                            MTLPrimitiveType::TriangleStrip,
                            0,
                            4,
                            cn,
                        );
                    }
                }
            }
        }
        enc.endEncoding();
        Some(cb)
    }
}

fn align(bytes: &mut Vec<u8>) {
    let pad = (256 - bytes.len() % 256) % 256;
    bytes.resize(bytes.len() + pad, 0);
}
