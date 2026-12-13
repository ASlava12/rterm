//! Per-request MCP server on Rook's private pipes. Only an immutable snapshot
//! crosses into the worker. It has no pane handle, PTY or application state.
use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{ChildStdin, ChildStdout};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grant {
    Once,
    Task,
    Deny,
}
pub(super) struct Permission {
    pub preview: String,
    pub code: Option<String>,
    pub answer: Option<mpsc::Sender<Grant>>,
}
pub(super) struct Server {
    pub snapshot: String,
    pub allowed: bool,
    pub prompts: mpsc::Sender<Permission>,
    pub progress: mpsc::Sender<&'static str>,
    pub wake: Option<crate::Waker>,
}

fn select(screen: &str, code: &str) -> mlua::Result<String> {
    use mlua::{ChunkMode, Error, HookTriggers, Lua, LuaOptions, StdLib, VmState};
    if code.len() > 4096 {
        return Err(Error::runtime("code limit"));
    }
    let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING, LuaOptions::default())?;
    lua.set_memory_limit(2 * 1024 * 1024)?;
    let start = Instant::now();
    let remaining = std::sync::atomic::AtomicUsize::new(500);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(1000),
        move |_, _| {
            if remaining.fetch_sub(1, Ordering::Relaxed) == 0
                || start.elapsed() > Duration::from_millis(100)
            {
                return Err(Error::runtime("budget"));
            }
            Ok(VmState::Continue)
        },
    );
    let env = lua.create_table()?;
    let globals = lua.globals();
    for key in ["pairs", "ipairs", "tonumber", "tostring", "type"] {
        env.set(key, globals.get::<mlua::Value>(key)?)?;
    }
    // String methods also use this table. Exclude patterns, dump, rep and
    // callbacks that could run unbounded work between VM instruction hooks.
    let strings = globals.get::<mlua::Table>("string")?;
    for key in [
        "find", "match", "gmatch", "gsub", "dump", "rep", "format", "pack", "unpack", "packsize",
    ] {
        strings.set(key, mlua::Value::Nil)?;
    }
    let contains =
        lua.create_function(|_, (line, term): (String, String)| Ok(line.contains(&term)))?;
    env.set("contains", contains)?;
    env.set("string", strings)?;
    let table = lua.create_table()?;
    for key in ["concat", "insert"] {
        table.set(
            key,
            globals
                .get::<mlua::Table>("table")?
                .get::<mlua::Function>(key)?,
        )?;
    }
    env.set("table", table)?;
    env.set("lines", lua.create_sequence_from(screen.lines())?)?;
    let result: String = lua
        .load(code)
        .set_mode(ChunkMode::Text)
        .set_environment(env)
        .eval()?;
    if result.len() > 8192
        || result
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Error::runtime("output limit"));
    }
    Ok(result)
}

fn tools() -> Value {
    json!({"tools":[
        {"name":"read_screen","description":"Request current terminal text from the user. For multi-step work call this first and request task access. Read-only snapshot, no desktop image.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"select_screen","description":"Local Lua 5.4 code mode for filtering or summarizing terminal output. Only returned text is shared. lines is a 1-based array. Use ipairs, pairs, contains(line,literal), string.lower/sub, table.insert/concat, tonumber, tostring. No patterns, IO, modules or shell. Return a string up to 8192 bytes. Example: local t={} for _,s in ipairs(lines) do if contains(s,'ERROR') then t[#t+1]=s end end return table.concat(t,'\\n')","inputSchema":{"type":"object","properties":{"code":{"type":"string","maxLength":4096}},"required":["code"],"additionalProperties":false}}
    ]})
}

impl Server {
    fn tool(&mut self, params: &Value) -> Result<Value, String> {
        let args = params["arguments"]
            .as_object()
            .ok_or("Недопустимые аргументы MCP")?;
        let (preview, code) = match params["name"].as_str() {
            Some("read_screen") if args.is_empty() => (self.snapshot.clone(), None),
            Some("select_screen") if args.len() == 1 => {
                let code = params["arguments"]["code"]
                    .as_str()
                    .ok_or("Ожидался код Lua")?;
                let output = select(&self.snapshot, code).map_err(|_| {
                    "Выборка Lua не выполнена или превышен лимит. Данные не отправлены."
                })?;
                (output, Some(code.to_owned()))
            }
            _ => return Err("Неизвестный запрос MCP".into()),
        };
        let _ = self.progress.send(if code.is_some() {
            "select_screen · выборка Lua готова"
        } else {
            "read_screen · запрошен текст панели"
        });
        if !self.allowed {
            let (answer, rx) = mpsc::channel();
            self.prompts
                .send(Permission {
                    preview: preview.clone(),
                    code,
                    answer: Some(answer),
                })
                .map_err(|_| "Отменено")?;
            if let Some(w) = &self.wake {
                w.wake();
            }
            match rx.recv_timeout(Duration::from_secs(120)) {
                Ok(Grant::Once) => {}
                Ok(Grant::Task) => self.allowed = true,
                _ => return Err("Доступ к экрану не предоставлен.".into()),
            }
        }
        let _ = self
            .progress
            .send("Результат MCP передан Rook · жду решения модели");
        if let Some(w) = &self.wake {
            w.wake();
        }
        let text = json!({"text":preview,"taskAccess":self.allowed}).to_string();
        Ok(json!({"content":[{"type":"text","text":text}]}))
    }
    pub(super) fn serve(
        mut self,
        mut stdin: ChildStdin,
        stdout: ChildStdout,
        input: Vec<u8>,
    ) -> Result<String, String> {
        let prompt = String::from_utf8(input).map_err(|_| "Некорректный запрос")?;
        writeln!(stdin, "{}", json!({"prompt":prompt,"maxCalls":1}))
            .map_err(|_| "Rook не принял запрос")?;
        let mut lines = BufReader::new(stdout);
        for _ in 0..10 {
            let mut line = String::new();
            (&mut lines)
                .take(524289)
                .read_line(&mut line)
                .map_err(|_| "Сбой связи MCP")?;
            if !line.ends_with('\n') {
                return Err("Rook не завершил обмен MCP. Проверьте версию Rook.".into());
            }
            let msg: Value = serde_json::from_str(&line).map_err(|_| "Некорректный ответ MCP")?;
            if msg["answer"].as_str().is_some_and(|s| s.len() <= 65536) {
                return Ok(line);
            }
            let result = match msg["method"].as_str() {
                Some("initialize") => {
                    json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"rterm","version":env!("CARGO_PKG_VERSION")}})
                }
                Some("notifications/initialized") => continue,
                Some("tools/list") => tools(),
                Some("tools/call") => self.tool(&msg["params"])?,
                _ => return Err("Неизвестный метод MCP".into()),
            };
            writeln!(
                stdin,
                "{}",
                json!({"jsonrpc":"2.0","id":msg["id"],"result":result})
            )
            .map_err(|_| "Rook отключился")?;
        }
        Err("Превышен лимит MCP".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_mode_has_no_host_capabilities_and_is_bounded() {
        assert_eq!(select("private\nERROR 1\nERROR 2",r#"local out={} for _,line in ipairs(lines) do if contains(line:lower(),'error') then table.insert(out,line) end end return table.concat(out,',')"#).unwrap(),"ERROR 1,ERROR 2");
        assert_eq!(select("","return tostring(os or io or require or load or _G or debug or pcall or dofile or string.dump or package)").unwrap(),"nil");
        for bad in [
            "while true do end",
            "local a='x' for i=1,28 do a=a..a end return a",
            "return lines[1]",
            "return os.getenv('HOME')",
            "return ('x'):rep(50000)",
        ] {
            assert!(select(&"a".repeat(9000), bad).is_err());
        }
    }

    #[test]
    fn code_preview_and_approval_are_bound_to_the_same_snapshot() {
        let (prompts, requests) = mpsc::channel();
        let mut server = Server {
            snapshot: "secret\nERROR".into(),
            allowed: false,
            prompts,
            progress: mpsc::channel().0,
            wake: None,
        };
        let job = std::thread::spawn(move || {
            let result = server
                .tool(&json!({"name":"select_screen","arguments":{"code":"return lines[2]"}}))
                .unwrap();
            assert!(!server.allowed);
            assert!(server
                .tool(&json!({"name":"read_screen","arguments":{}}))
                .is_err());
            result
        });
        let preview = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(preview.preview, "ERROR");
        preview.answer.unwrap().send(Grant::Once).unwrap();
        requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .answer
            .unwrap()
            .send(Grant::Deny)
            .unwrap();
        let text = job.join().unwrap().to_string();
        assert!(text.contains("ERROR") && !text.contains("secret"));
    }
}
