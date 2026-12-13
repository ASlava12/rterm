//! Proportional labels anchored to the same slots as the mouse hit tests.
//! Each visible label has its own origin so font advances never move its neighbours.
use super::*;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Labels(Vec<Buffer>);

pub(super) struct Grid {
    pub cell: f32,
    pub line: f32,
    pub size: f32,
    pub mono: Family<'static>,
}

impl Labels {
    pub fn draw<'a>(
        &'a mut self,
        fonts: &mut FontSystem,
        grid: &Grid,
        spans: &SpanList<'_>,
        rect: PaneRect,
        clip: (f32, f32),
        areas: &mut Vec<TextArea<'a>>,
    ) {
        let mut positions = Vec::new();
        let mut x = rect.left;
        let mut y = rect.top;
        for &(span, color, bold) in spans {
            for part in span.split_inclusive('\n') {
                let text = part.trim();
                let left = x + (part.len() - part.trim_start_matches(' ').len()) as f32 * grid.cell;
                x += part.trim_end_matches('\n').width() as f32 * grid.cell;
                if !text.is_empty() && x > clip.0 && left < clip.1 {
                    positions.push((left, y, text, color, bold));
                }
                if part.ends_with('\n') {
                    x = rect.left;
                    y += grid.line;
                }
            }
        }
        let metrics = Metrics::new(grid.size * 0.96, grid.line);
        while self.0.len() < positions.len() {
            let mut buffer = Buffer::new(fonts, metrics);
            buffer.set_wrap(fonts, Wrap::None);
            self.0.push(buffer);
        }
        let family = if cfg!(target_os = "macos") {
            Family::Name("Helvetica Neue")
        } else if cfg!(target_os = "windows") {
            Family::Name("Segoe UI")
        } else {
            Family::SansSerif
        };
        for (buffer, (left, top, text, rgb, bold)) in self.0.iter_mut().zip(positions) {
            buffer.set_metrics(fonts, metrics);
            buffer.set_monospace_width(fonts, None);
            let mut attrs = Attrs::new().family(family);
            if bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            buffer.set_text(fonts, text, attrs, Shaping::Advanced);
            buffer.shape_until_scroll(fonts, false);
            let width = buffer.layout_runs().next().map_or(0., |run| run.line_w);
            // Wide glyphs may exceed their slot. Fall back to the terminal face
            // for that label instead of hiding part of a command or prompt.
            let available =
                (rect.left + rect.width - left).min((text.width() as f32 + 1.) * grid.cell);
            if width > available {
                buffer.set_monospace_width(fonts, Some(grid.cell));
                buffer.set_text(
                    fonts,
                    text,
                    Attrs::new().family(grid.mono),
                    Shaping::Advanced,
                );
                buffer.shape_until_scroll(fonts, false);
            }
            areas.push(TextArea {
                buffer,
                left,
                top,
                scale: 1.,
                bounds: TextBounds {
                    left: clip.0 as i32,
                    right: clip.1 as i32,
                    top: rect.top as i32,
                    bottom: (rect.top + rect.height) as i32,
                },
                default_color: GlyphColor::rgb(rgb[0], rgb[1], rgb[2]),
                custom_glyphs: &[],
            });
        }
    }
}
