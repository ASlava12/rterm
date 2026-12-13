//! File and Git snapshots. Only a submitted project prompt receives their bytes.
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{DynamicImage, ImageFormat, ImageReader};
use serde_json::{json, Value};
use std::{
    io::{Cursor, Read},
    path::PathBuf,
    sync::mpsc,
};

const IMAGE: usize = 2 * 1024 * 1024;
const TEXT: usize = 256 * 1024;
const MAX: usize = 4;

pub(super) struct Attachment {
    pub name: String,
    pub detail: String,
    pub preview: Option<egui::ColorImage>,
    pub texture: Option<egui::TextureHandle>,
    content: Content,
}
enum Content {
    Image(&'static str, Vec<u8>),
    Text(String),
}

impl Attachment {
    fn encode(
        name: String,
        image: DynamicImage,
        original: Option<(&'static str, Vec<u8>)>,
    ) -> Result<Self, String> {
        let (mime, bytes) = if let Some(source) = original {
            source
        } else {
            let mut out = Cursor::new(Vec::new());
            image
                .write_to(&mut out, ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            ("image/png", out.into_inner())
        };
        if bytes.len() > IMAGE {
            return Err("Изображение больше 2 МиБ".into());
        }
        let detail = format!(
            "{} × {} · {} КиБ",
            image.width(),
            image.height(),
            bytes.len().div_ceil(1024)
        );
        let thumb = image.thumbnail(220, 160).to_rgba8();
        let preview = egui::ColorImage::from_rgba_unmultiplied(
            [thumb.width() as usize, thumb.height() as usize],
            thumb.as_raw(),
        );
        Ok(Self {
            name,
            detail,
            preview: Some(preview),
            texture: None,
            content: Content::Image(mime, bytes),
        })
    }

    fn file(path: PathBuf) -> Result<Self, String> {
        if !path.is_absolute() || !path.is_file() {
            return Err("Укажите полный путь к локальному файлу".into());
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take((IMAGE + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.is_empty() || bytes.len() > IMAGE {
            return Err("Нужен непустой файл до 2 МиБ".into());
        }
        if let Ok(format) = image::guess_format(&bytes) {
            let mime = match format {
                ImageFormat::Png => "image/png",
                ImageFormat::Jpeg => "image/jpeg",
                ImageFormat::Gif => "image/gif",
                ImageFormat::WebP => "image/webp",
                _ => return Err("Поддерживаются PNG, JPEG, GIF и WebP".into()),
            };
            let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(4096);
            limits.max_image_height = Some(4096);
            limits.max_alloc = Some(96 * 1024 * 1024);
            reader.limits(limits);
            let decoded = reader
                .decode()
                .map_err(|e| format!("Не удалось открыть изображение · {e}"))?;
            return Self::encode(name, decoded, Some((mime, bytes)));
        }
        if bytes.len() > TEXT || bytes.contains(&0) {
            return Err("Нужен текст UTF-8 до 256 КиБ или изображение".into());
        }
        let text = String::from_utf8(bytes).map_err(|_| "Нужен текст UTF-8 или изображение")?;
        Ok(Self {
            name,
            detail: format!("{} байт · UTF-8", text.len()),
            preview: None,
            texture: None,
            content: Content::Text(text),
        })
    }
    fn clipboard() -> Result<Self, String> {
        let data = arboard::Clipboard::new()
            .and_then(|mut c| c.get_image())
            .map_err(|_| "В буфере нет изображения")?;
        if !(1..=4096).contains(&data.width) || !(1..=4096).contains(&data.height) {
            return Err("Максимум 4096 пикселей по каждой стороне".into());
        }
        let rgba = image::RgbaImage::from_raw(
            data.width as u32,
            data.height as u32,
            data.bytes.into_owned(),
        )
        .ok_or("Недопустимый формат изображения")?;
        Self::encode("Снимок.png".into(), rgba.into(), None)
    }
    fn block(&self) -> Value {
        match &self.content {
            Content::Image(mime, data) => {
                json!({"type":"image","uri":self.name,"mimeType":mime,"data":STANDARD.encode(data)})
            }
            Content::Text(text) => {
                json!({"type":"resource","resource":{"uri":self.name,"mimeType":"text/plain","text":text}})
            }
        }
    }
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            Content::Text(s) => Some(s),
            _ => None,
        }
    }
    fn text_len(&self) -> usize {
        match &self.content {
            Content::Text(s) => s.len(),
            _ => 0,
        }
    }
}

pub(super) fn prompt(text: &str, files: &[Attachment]) -> Vec<Value> {
    std::iter::once(json!({"type":"text","text":text}))
        .chain(files.iter().map(Attachment::block))
        .collect()
}

#[derive(Default)]
pub(super) struct Draft {
    pub files: Vec<Attachment>,
    loading: Vec<mpsc::Receiver<Result<Attachment, String>>>,
    pub error: Option<String>,
}
impl Draft {
    pub fn ready(&self) -> bool {
        self.loading.is_empty() && self.error.is_none()
    }
    pub fn visible(&self) -> bool {
        !self.ready() || !self.files.is_empty()
    }
    pub fn loading(&self) -> bool {
        !self.loading.is_empty()
    }
    pub fn attach_review(&mut self, name: String, text: String) -> bool {
        if !self.ready() {
            return false;
        }
        if self
            .files
            .iter()
            .any(|f| f.name == name && f.text() == Some(&text))
        {
            return true;
        }
        let detail = format!("Git · {} байт", text.len());
        if self.files.len() >= MAX {
            self.error = Some("Максимум четыре вложения".into());
        } else if self.files.iter().map(Attachment::text_len).sum::<usize>() + text.len() > TEXT {
            self.error =
                Some("Общий размер текста превышает 256 КиБ. Выберите меньший фрагмент.".into());
        } else {
            self.files.push(Attachment {
                name,
                detail,
                preview: None,
                texture: None,
                content: Content::Text(text),
            });
            return true;
        }
        false
    }
    pub fn load(&mut self, path: Option<PathBuf>) {
        if self.files.len() + self.loading.len() >= MAX {
            self.error = Some("Максимум четыре вложения".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.loading.push(rx);
        std::thread::spawn(move || {
            let result = match path {
                Some(path) => Attachment::file(path),
                None => Attachment::clipboard(),
            };
            let _ = tx.send(result);
        });
    }
    pub fn poll(&mut self) {
        while let Some(rx) = self.loading.first() {
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => Err("Ошибка загрузки".into()),
            };
            self.loading.remove(0);
            match result {
                Ok(file)
                    if self.files.iter().map(Attachment::text_len).sum::<usize>()
                        + file.text_len()
                        <= TEXT =>
                {
                    self.files.push(file)
                }
                Ok(_) => self.error = Some("Общий размер текста превышает 256 КиБ".into()),
                Err(e) => self.error = Some(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::{acp::Worker, project::Project, Panel};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn text(name: &str, size: usize) -> Attachment {
        Attachment {
            name: name.into(),
            detail: "UTF-8".into(),
            preview: None,
            texture: None,
            content: Content::Text("x".repeat(size)),
        }
    }

    #[test]
    fn repeat_review_at_capacity_does_not_invalidate_draft() {
        let mut d = Draft::default();
        for i in 0..MAX {
            assert!(d.attach_review(i.to_string(), "a".repeat(TEXT / MAX)));
        }
        assert!(d.attach_review("0".into(), "a".repeat(TEXT / MAX)));
        assert!(d.ready());
        assert_eq!(d.files.len(), MAX);
        assert!(!d.attach_review("extra".into(), "b".into()));
        assert!(!d.ready());
    }

    #[test]
    fn bounded_and_ordered() {
        let mut draft = Draft::default();
        for size in [TEXT, 1, 1, 1] {
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(text("note", size))).ok().unwrap();
            draft.loading.push(rx);
        }
        draft.load(None);
        assert!(draft.error.is_some());
        draft.poll();
        assert_eq!(draft.files.len(), 1);
        assert!(!draft.ready());
        assert!(Attachment::file(PathBuf::from("relative")).is_err());
    }

    #[test]
    fn queued_message_owns_attachments() {
        let mut p = Panel {
            question: "первый".into(),
            project: Some(Project {
                accepting: true,
                worker: Some(Worker {
                    events: mpsc::channel().1,
                    answers: mpsc::channel().0,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        p.project
            .as_mut()
            .unwrap()
            .attachments
            .files
            .push(text("one", 2));
        assert!(p.local(None));
        let project = p.project.as_mut().unwrap();
        assert!(project.attachments.files.is_empty());
        project.attachments.files.push(text("two", 3));
        assert_eq!(project.queue[0].files[0].name, "one");
        assert_eq!(
            prompt("test", &project.queue[0].files)[1]["resource"]["text"],
            "xx"
        );
        assert_eq!(
            prompt("test", &project.attachments.files)[1]["resource"]["text"],
            "xxx"
        );
    }

    #[test]
    fn embedded_png_is_named_and_previewed() {
        let a =
            Attachment::encode("demo.png".into(), DynamicImage::new_rgba8(32, 16), None).unwrap();
        assert!(a.preview.is_some());
        let blocks = prompt("test", &[a]);
        assert_eq!(blocks[1]["mimeType"], "image/png");
        assert_eq!(blocks[1]["uri"], "demo.png");
        assert!(blocks[1]["data"].as_str().unwrap().starts_with("iVBOR"));
    }

    #[test]
    #[ignore = "run with tests/rook_attachments.py and local fixture provider"]
    fn project_attachment_round_trip() {
        let dir = PathBuf::from(std::env::var_os("RTERM_TEST_ATTACHMENTS").unwrap());
        let mut p = Panel {
            project: Some(Project {
                cwd: dir.to_string_lossy().into_owned(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let note = dir.join("проба.txt");
        let png = dir.join("screen.png");
        fs::write(&note, "original-937").unwrap();
        DynamicImage::new_rgba8(16, 16).save(&png).unwrap();
        p.drop_file(png);
        p.question = format!("/attach {}\ncheck attached files", note.display());
        assert!(p.local(None));
        assert_eq!(p.question, "check attached files");
        let draft = &mut p.project.as_mut().unwrap().attachments;
        let start = Instant::now();
        while draft.loading() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
            draft.poll();
        }
        assert!(draft.ready(), "{:?}", draft.error);
        assert_eq!(draft.files.len(), 2);
        fs::write(note, "replacement-836").unwrap();
        assert!(p.local(None));
        assert!(p.project_busy());
        while p.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(40));
            p.poll_project(None);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(p.answer.contains("attachments-ok"), "{}", p.answer);
        assert!(p.sent.contains("screen.png") && p.sent.contains("проба.txt"));
        assert!(!p.sent.contains("original-937"));
    }
}
