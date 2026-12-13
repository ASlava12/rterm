//! Offscreen rendering with synthetic data. No live PTY, model, or user profile.
use super::*;
use egui::{pos2, vec2, Context, RawInput, Rect};

fn example(index: u64) -> Panel {
    let mut p = Panel {
        chat_id: index,
        visible: true,
        policy: Policy::Autonomous,
        chat_tabs: vec![
            chats::ChatTab {
                id: index,
                label: "root@web".into(),
                busy: index == 1,
                pending: index == 2,
                ..Default::default()
            },
            chats::ChatTab {
                id: 10 + index,
                label: "build".into(),
                unread: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    p.history.push_back(Turn {
        question: "Покажи список контейнеров".into(),
        answer: "docker ps -a".into(),
        command: true,
        output: terminal_output::Output::from_result(&serde_json::json!({"visibleOutput":"NAME    STATUS\napi     Exited (137)\nworker  Up 3 days\nredis   Up 3 days"})),
        exit: Some((0, Some(438))),
        ..Default::default()
    });
    p.sent = "Почему контейнер api остановился?".into();
    if index == 1 {
        p.job = Some(Job {
            result: mpsc::channel().1,
            _cancel: mpsc::channel().0,
        });
        p.activity.push("read_screen · читаю вывод");
        p.activity.push("Жду ответа модели");
        p.activity.started = Some(Instant::now() - Duration::from_secs(17));
        p.question = "А что с базой данных?".into();
    } else {
        p.answer = "docker logs --tail 50 api".into();
        p.proposal = Some(p.answer.clone());
    }
    p
}

#[test]
#[ignore = "set RTERM_PANEL_PREVIEW to a PNG path on a machine with a GPU"]
fn panel_preview() {
    let path = std::env::var_os("RTERM_PANEL_PREVIEW").unwrap();
    let (width, height) = (640, 490);
    let ctx = Context::default();
    let mut panels = [example(1), example(2)];
    if std::env::var_os("RTERM_PREVIEW_TMUX").is_some() {
        for p in &mut panels {
            p.tmux_id = Some(12);
            p.viewed_from = Some(3);
            p.chat_tabs[0].label = "%12 · web".into();
        }
    }
    if std::env::var_os("RTERM_PREVIEW_ERRORS").is_some() {
        for p in &mut panels {
            p.inspector = Some(tool_output::Viewer::terminal(
                "cargo build".into(),
                "Compiling server v0.2.0
error[E0308]: mismatched types
  --> src/main.rs:34:5
   |
34 |     Ok(false)
   |     ^^^^^^^^^ expected u32

error: could not compile server".into(),
                Some(101),
                "По меткам оболочки",
            ));
        }
        panels[1].inspector.as_mut().unwrap().locate("error[E0308]");
    }
    if std::env::var_os("RTERM_PREVIEW_RESULT").is_some() {
        let id = panels[1].history[0].output.as_ref().unwrap().id;
        panels[1].inspect_output(id);
    }
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output.append(ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(
                    pos2(0., 0.),
                    vec2(width as f32, height as f32),
                )),
                ..Default::default()
            },
            |ctx| {
                for (p, (x, w, target, active)) in panels.iter_mut().zip([
                    (0., 350., "1  /  Панель 2   ·   root@web", true),
                    (352., 288., "3  /  Панель 1   ·   root@web", false),
                ]) {
                    p.widgets(
                        ctx,
                        Rect::from_min_size(pos2(x, 0.), vec2(w, height as f32)),
                        target,
                        active,
                        false,
                    );
                }
            },
        ));
    }
    let adapter =
        pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default())).unwrap();
    let (dev, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let tex = dev.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let mut renderer = egui_wgpu::Renderer::new(&dev, format, None, 1, false);
    for (id, delta) in &output.textures_delta.set {
        renderer.update_texture(&dev, &queue, *id, delta);
    }
    let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    let mut encoder = dev.create_command_encoder(&Default::default());
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [width, height],
        pixels_per_point: 1.,
    };
    queue.submit(renderer.update_buffers(&dev, &queue, &mut encoder, &jobs, &screen));
    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 0.095,
                    g: 0.12,
                    b: 0.155,
                    a: 1.,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
    let buf = dev.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(width * height * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::ImageCopyBuffer {
            buffer: &buf,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    dev.poll(wgpu::Maintain::Wait);
    image::save_buffer(
        path,
        &buf.slice(..).get_mapped_range(),
        width,
        height,
        image::ColorType::Rgba8,
    )
    .unwrap();
}
