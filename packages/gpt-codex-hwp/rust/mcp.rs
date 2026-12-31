//! Single-document stdio server. Only the launching user chooses paths.
//! Requests can read the initial snapshot or publish one new HWPX.
use super::{compose, search, session::Reader, Result, MIB};
use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use std::{
    fs::File,
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
};

const FRAME: usize = 25 * MIB;
const VERSION: &str = "2025-06-18";

// Keep explicit null distinct from omission for notification IDs and arguments.
fn present<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct Message<'a> {
    jsonrpc: String,
    #[serde(default, borrow, deserialize_with = "present")]
    id: Option<&'a RawValue>,
    method: String,
    #[serde(default, borrow, deserialize_with = "present")]
    params: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Call<'a> {
    name: String,
    #[serde(default, borrow, deserialize_with = "present")]
    arguments: Option<&'a RawValue>,
}

#[derive(PartialEq)]
enum Phase {
    New,
    Negotiated,
    Ready,
}
struct Server {
    phase: Phase,
    workspace: Option<crate::workspace::Workspace>,
    reader: Option<Reader>,
    edit: Option<crate::edit::Snapshot>,
    template: Option<crate::typography::Profile>,
    output: Option<PathBuf>,
    published: bool,
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("output")?)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"description":description,
        "inputSchema":{"type":"object","properties":properties,"additionalProperties":false,"required":required}})
}

fn number(min: f64, max: f64) -> Value {
    json!({"type":"number","minimum":min,"maximum":max})
}
fn integer(min: u32, max: u32) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}
pub(crate) fn read_tool() -> Value {
    tool("hwp_read_native","고정된 HWP·HWPX 스냅샷을 읽습니다. UTF-16 범위의 limit 합계는 64000 이하입니다. 기본은 첫 64000자입니다. 구조 정보에는 표·그림·수식이 포함됩니다.",
         json!({"structure":{"type":"boolean"},"search_from":integer(0,2147483647),
         "queries":{"type":"array","minItems":1,"maxItems":180,"items":{"type":"string","minLength":1,"maxLength":128}},
         "ranges":{"type":"array","minItems":1,"maxItems":256,"items":{"type":"object","additionalProperties":false,
             "required":["offset","limit"],"properties":{"offset":integer(0,2147483647),"limit":integer(2,64000)}}}}),&[])
}
pub(crate) fn write_tool() -> Value {
    let data = json!({"type":"string","minLength":1});
    tool("hwp_generate_hwpx_native","사용자가 지정한 새 파일 하나에 저장합니다. Markdown 표, {{page}}, {{column}}, {{image:id:40mm}}, 별도 줄의 $$...$$ 기초 수식을 지원합니다. 수식 개체를 만들려면 equations를 \"latex\"로 지정하세요. 기본값은 일반 텍스트입니다. 그림마다 png_base64, jpeg_base64, bmp_base64 중 하나만 넣으세요. 기본 PNG, 사진 압축은 encoding=jpeg. 원본 서식보다 layout 지정값이 우선하며 typography=auto는 누락값을 용도에 맞춥니다.",
         json!({"markdown":{"type":"string","minLength":1,"maxLength":5000000},
            "equations":{"type":"string","enum":["literal","latex"]},
            "layout":{"type":"object","additionalProperties":false,"properties":{
                "preset":{"type":"string","enum":["a4","a5","a3","b4","exam","newspaper"]},
                "width_mm":number(50.,1000.),"height_mm":number(50.,1000.),"margin_mm":number(3.,150.),
                "gap_mm":number(1.,50.),"columns":integer(1,6),"font_pt":number(7.,32.),"line_spacing":integer(110,200),
                "inherit_page":{"type":"boolean"},
                "margins_mm":{"type":"array","items":number(3.,150.),"minItems":4,"maxItems":4},
                "align":{"type":"string","enum":["JUSTIFY","LEFT","CENTER","RIGHT"]},
                "char_width":integer(50,200),"indent_pt":number(-72.,72.),
                "before_pt":number(0.,72.),"after_pt":number(0.,72.),
                "cell_padding_pt":{"type":"array","items":number(0.,20.),"minItems":2,"maxItems":2},
                "letter_spacing":{"type":"integer","minimum":-20,"maximum":30},
                "font_name":{"type":"string","minLength":1,"maxLength":64},
                "latin_font_name":{"type":"string","minLength":1,"maxLength":64},
                "typography":{"type":"string","enum":["auto"]}}},
            "images":{"type":"array","maxItems":64,"items":{"type":"object","additionalProperties":false,
                "required":["id"],"properties":{"id":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9-]{0,31}$"},
                  "width_mm":number(1.,1000.),"png_base64":data,"jpeg_base64":data,"bmp_base64":data,"encoding":{"type":"string","enum":["png","jpeg"]}}}}}),&["markdown"])
}

fn edit_tools(tools: &mut Vec<Value>, writable: bool) {
    tools.push(tool(
        "hwp_detect_format_native",
        "문서 구조를 읽고 HWP와 HWPX를 식별합니다.",
        json!({}),
        &[],
    ));
    tools.push(tool("hwp_validate_native","고정한 문서의 본문 파싱과 HWPX의 ZIP 항목 CRC를 확인합니다. 렌더링 검사는 포함하지 않습니다.",json!({}),&[]));
    if !writable {
        return;
    }
    let changes = json!({"changes":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,
        "properties":{"find":{"type":"string","minLength":1,"maxLength":256},"replace":{"type":"string","maxLength":8192},"expected":integer(1,100000)},
        "required":["find","replace","expected"]}}});
    tools.push(tool("hwp_patch_document_native","한 HWPX 텍스트 요소 안에서 원문을 일괄 교체합니다. 예상 횟수 expected가 모두 맞을 때만 새 파일로 저장합니다.",changes.clone(),&["changes"]));
    tools.push(tool(
        "hwp_fill_form_native",
        "{{과목}}처럼 표시한 일반 텍스트 칸을 채웁니다. find에는 중괄호 없이 이름만 넣습니다.",
        changes,
        &["changes"],
    ));
    let data = json!({"type":"string","minLength":1});
    tools.push(tool("hwp_replace_image_native","기존 BinData/image1.png의 id는 image1입니다. 원래 픽셀 크기와 같은 그림을 PNG로 교체합니다.",json!({"id":{"type":"string","pattern":"^[A-Za-z0-9_-]{1,64}$"},"png_base64":data,"bmp_base64":data,"jpeg_base64":data}),&["id"]));
}

impl Server {
    fn call(&mut self, call: Call<'_>) -> std::result::Result<String, &'static str> {
        let args = call.arguments.map_or("{}", RawValue::get);
        if !args.starts_with('{') {
            return Err("INVALID_ARGUMENTS");
        }
        match call.name.as_str() {
            "hwp_validate_native" | "hwp_detect_format_native" if self.edit.is_some() => {
                if args.len() > 1024 || serde_json::from_str::<Value>(args).ok() != Some(json!({}))
                {
                    return Err("INVALID_ARGUMENTS");
                }
                let value = self.edit.as_mut().unwrap().validate().map_err(|err| {
                    match err.to_string().as_str() {
                        "protected" | "signed" => "DOCUMENT_PROTECTED",
                        _ => "INVALID_DOCUMENT",
                    }
                })?;
                if call.name == "hwp_detect_format_native" {
                    Ok(json!({"format":value["format"],"bytes":value["bytes"]}).to_string())
                } else {
                    Ok(value.to_string())
                }
            }
            name @ ("hwp_patch_document_native"
            | "hwp_fill_form_native"
            | "hwp_replace_image_native")
                if self.edit.is_some() && self.output.is_some() =>
            {
                let path = self.output.as_ref().unwrap();
                if self.published || path.symlink_metadata().is_ok() {
                    return Err("OUTPUT_EXISTS");
                }
                let result = self
                    .edit
                    .as_mut()
                    .unwrap()
                    .edit(name, args, path)
                    .map_err(|err| match err.to_string().as_str() {
                        "count" => "COUNT_MISMATCH",
                        "overlap" => "OVERLAPPING_MATCHES",
                        "protected" | "signed" => "DOCUMENT_PROTECTED",
                        "unsupported edit" => "UNSUPPORTED_EDIT",
                        "dimensions" => "IMAGE_SIZE_MISMATCH",
                        "section size" | "size" | "limit" => "DOCUMENT_LIMIT",
                        _ if path.symlink_metadata().is_ok() => "OUTPUT_EXISTS",
                        _ => "INVALID_EDIT",
                    })?;
                self.published = true;
                Ok(result.to_string())
            }
            "hwp_style_native" if self.template.is_some() => {
                if args.len() > 1024 || serde_json::from_str::<Value>(args).ok() != Some(json!({}))
                {
                    return Err("INVALID_ARGUMENTS");
                }
                serde_json::to_string(&self.template).map_err(|_| "INVALID_DOCUMENT")
            }
            "hwp_read_native" if self.reader.is_some() => {
                if args.len() > 192 * 1024 {
                    return Err("REQUEST_LIMIT");
                }
                let req: search::Request =
                    serde_json::from_str(args).map_err(|_| "INVALID_RANGE")?;
                let mut answer = Vec::new();
                self.reader
                    .as_mut()
                    .unwrap()
                    .query(req.with_default_range(), &mut answer)
                    .map_err(|e| match e.to_string().as_str() {
                        "protected" | "signed" => "DOCUMENT_PROTECTED",
                        "session limit" => "SESSION_LIMIT",
                        "query" | "range" | "query count" | "search cursor" => "INVALID_RANGE",
                        _ => "DOCUMENT_UNAVAILABLE",
                    })?;
                String::from_utf8(answer).map_err(|_| "INVALID_DOCUMENT")
            }
            "hwp_generate_hwpx_native" if self.output.is_some() => {
                if self.published {
                    return Err("OUTPUT_EXISTS");
                }
                if args.len() > 24 * MIB {
                    return Err("REQUEST_LIMIT");
                }
                let path = self.output.as_ref().unwrap();
                if path.symlink_metadata().is_ok() {
                    return Err("OUTPUT_EXISTS");
                }
                let (bytes, counts) = compose::compose_json(
                    args.as_bytes(),
                    self.template.as_ref(),
                )
                .map_err(|err| match err.to_string().as_str() {
                    "table" => "INVALID_TABLE",
                    "unknown image" => "UNKNOWN_IMAGE",
                    "picture" | "binding" | "bindings" | "image format" => "INVALID_IMAGE_BINDING",
                    "image boundary" => "IMAGE_END_MARKER_REQUIRED",
                    "base64" => "INVALID_IMAGE",
                    "empty markdown" => "EMPTY_MARKDOWN",
                    "empty or trailing break" => "INVALID_BREAK",
                    "width" | "dimensions" | "pixel budget" | "animation" => "INVALID_IMAGE",
                    "equations" | "equation" | "equation fit" => "INVALID_EQUATION",
                    "layout" => "INVALID_LAYOUT",
                    _ => "INVALID_DOCUMENT",
                })?;
                publish(path, &bytes).map_err(|_| {
                    if path.symlink_metadata().is_ok() {
                        "OUTPUT_EXISTS"
                    } else {
                        "OUTPUT_UNAVAILABLE"
                    }
                })?;
                self.published = true;
                Ok(json!({"saved":true,"bytes":bytes.len(),"counts":counts}).to_string())
            }
            _ => Err("TOOL_UNAVAILABLE"),
        }
    }

    fn reply(&mut self, line: &[u8]) -> Option<Value> {
        let msg: Message = match serde_json::from_slice(line) {
            Ok(msg) => msg,
            Err(e) => {
                return Some(if e.is_data() {
                    error(Value::Null, -32600, "Invalid Request")
                } else {
                    error(Value::Null, -32700, "Parse error")
                })
            }
        };
        if msg.jsonrpc != "2.0" || !line.trim_ascii_start().starts_with(b"{") {
            return Some(error(Value::Null, -32600, "Invalid Request"));
        }
        let params = msg.params.map_or("{}", RawValue::get);
        let Some(raw) = msg.id else {
            if !params.starts_with('{') {
                return None;
            }
            if msg.method == "notifications/initialized" && self.phase == Phase::Negotiated {
                self.phase = Phase::Ready;
            }
            return None;
        };
        let id: Value = serde_json::from_str(raw.get()).unwrap_or(Value::Null);
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(Value::Null, -32600, "Invalid Request"));
        }
        if !params.starts_with('{') {
            return Some(error(id, -32602, "Invalid params"));
        }
        let result = match msg.method.as_str() {
            "ping" => json!({}),
            "initialize" if self.phase == Phase::New => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Init {
                    protocol_version: String,
                    capabilities: serde_json::Map<String, Value>,
                    client_info: ClientInfo,
                }
                #[derive(Deserialize)]
                struct ClientInfo {
                    name: String,
                    version: String,
                }
                let Ok(init) = serde_json::from_str::<Init>(params) else {
                    return Some(error(id, -32602, "Invalid params"));
                };
                let _ = init.capabilities;
                if init.protocol_version.is_empty()
                    || init.client_info.name.is_empty()
                    || init.client_info.version.is_empty()
                {
                    return Some(error(id, -32602, "Invalid params"));
                }
                self.phase = Phase::Negotiated;
                json!({"protocolVersion":VERSION,"capabilities":{"tools":{}},
                "serverInfo":{"name":"codex-hwp-native","version":env!("CARGO_PKG_VERSION")}})
            }
            _ if self.phase != Phase::Ready => return Some(error(id, -32002, "Not initialized")),
            "tools/list" => {
                let mut tools = Vec::new();
                if let Some(workspace) = &self.workspace {
                    tools.extend(workspace.tools());
                }
                if self.edit.is_some() {
                    edit_tools(&mut tools, self.output.is_some());
                }
                if self.template.is_some() {
                    tools.push(tool("hwp_style_native","사용자가 지정한 HWPX 양식에서 감지한 본문 글꼴, 크기(pt), 자간·행간·장평(%), 정렬, 문단 간격, 표 여백과 용지 정보를 조회합니다. 용지와 단 구성은 layout.inherit_page=true일 때만 상속됩니다.",json!({}),&[]))
                }
                if self.reader.is_some() {
                    tools.push(read_tool())
                }
                if self.output.is_some() {
                    tools.push(write_tool())
                }
                json!({"tools":tools})
            }
            "tools/call" => {
                let Ok(call) = serde_json::from_str::<Call>(params) else {
                    return Some(error(id, -32602, "Invalid params"));
                };
                if let Some(workspace) = &mut self.workspace {
                    if workspace.knows(&call.name) {
                        let args = call.arguments.map_or("{}", RawValue::get);
                        let Ok(args) = serde_json::from_str(args) else {
                            return Some(error(id, -32602, "Invalid params"));
                        };
                        let result = workspace.execute(&call.name, args);
                        return Some(json!({"jsonrpc":"2.0","id":id,"result":result}));
                    }
                }
                let (failed, text) = match self.call(call) {
                    Ok(text) => (false, text),
                    Err("TOOL_UNAVAILABLE") => return Some(error(id, -32602, "Unknown tool")),
                    Err(code) => (true, code.to_string()),
                };
                json!({"content":[{"type":"text","text":text}],"isError":failed})
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

pub fn serve(input: impl BufRead, output: impl Write) -> Result<()> {
    let mut args = std::env::args_os().skip(2);
    let mut server = Server {
        phase: Phase::New,
        workspace: None,
        reader: None,
        edit: None,
        template: None,
        output: None,
        published: false,
    };
    while let Some(flag) = args.next() {
        let path = PathBuf::from(args.next().ok_or("path")?);
        if !path.is_absolute() {
            return Err("absolute path required".into());
        }
        match flag.to_str() {
            Some("--root") if server.workspace.is_none() => {
                server.workspace = Some(crate::workspace::Workspace::new(&path)?);
            }
            Some("--edit") if server.edit.is_none() => {
                server.edit = Some(crate::edit::Snapshot::open(&path)?);
            }
            Some("--template") if server.template.is_none() && path.is_file() => {
                server.template = Some(crate::typography::inspect(File::open(path)?)?);
            }
            Some("--input") if server.reader.is_none() => {
                if !path.is_file() {
                    return Err("input".into());
                }
                server.reader = Some(Reader::standalone(File::open(path)?));
            }
            Some("--output")
                if server.output.is_none()
                    && path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("hwpx")) =>
            {
                server.output = Some(path);
            }
            _ => return Err("option".into()),
        }
    }
    if server.workspace.is_none()
        && server.reader.is_none()
        && server.output.is_none()
        && server.template.is_none()
        && server.edit.is_none()
    {
        return Err("no tools".into());
    }
    pump(&mut server, input, output)
}

fn pump(server: &mut Server, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if input
            .by_ref()
            .take((FRAME + 1) as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.len() > FRAME {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            serde_json::to_writer(&mut output, &error(Value::Null, -32600, "REQUEST_LIMIT"))?;
            output.write_all(b"\n")?;
            output.flush()?;
            line = Vec::new();
            continue;
        }
        if !line.ends_with(b"\n") {
            return Err("frame".into());
        }
        if let Some(result) = server.reply(&line) {
            serde_json::to_writer(&mut output, &result)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        if line.capacity() > MIB {
            line = Vec::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initialization_order_and_notifications_gate_all_writes() {
        let dir = tempfile::tempdir().unwrap();
        for seq in 0..4usize.pow(5) {
            let path = dir.path().join(format!("{seq}.hwpx"));
            let mut server = Server {
                phase: Phase::New,
                workspace: None,
                reader: None,
                edit: None,
                template: None,
                output: Some(path.clone()),
                published: false,
            };
            let (mut negotiated, mut ready, mut saved) = (false, false, false);
            for n in 0..5 {
                let action = (seq >> (2 * n)) & 3;
                let line = match action {
                    0 => {
                        r#"{"jsonrpc":"2.0","method":"initialize","id":0,"params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#
                    }
                    1 => r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                    2 => {
                        r#"{"jsonrpc":"2.0","method":"tools/call","id":"go","params":{"name":"hwp_generate_hwpx_native","arguments":{"markdown":"ok"}}}"#
                    }
                    _ => {
                        r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"hwp_generate_hwpx_native","arguments":{"markdown":"bad"}}}"#
                    }
                };
                let response = server.reply(line.as_bytes());
                if action == 0 {
                    negotiated = true;
                }
                if action == 1 && negotiated {
                    ready = true;
                }
                if action == 2 {
                    let success = response.unwrap()["result"]["isError"] == false;
                    assert_eq!(success, ready && !saved);
                    saved |= success;
                } else if action != 0 {
                    assert!(response.is_none());
                }
                assert_eq!(server.published, saved);
            }
            assert_eq!(path.exists(), saved);
        }
    }

    #[test]
    fn malformed_frames_do_not_commit_state() {
        let mut server = Server {
            phase: Phase::New,
            workspace: None,
            reader: None,
            edit: None,
            template: None,
            output: None,
            published: false,
        };
        for line in [
            r#"{"jsonrpc":"2.0","method":"initialize","id":0,"params":{"protocolVersion":"1"}}"#,
            r#"{"jsonrpc":"2.0","method":"initialize","id":null}"#,
            r#"{"jsonrpc":"2.0","method":"initialize","method":"ping","id":1}"#,
            r#"["2.0",1,"initialize",{}]"#,
            "{",
        ] {
            assert!(server
                .reply(line.as_bytes())
                .unwrap()
                .get("error")
                .is_some());
            assert!(server.phase == Phase::New);
        }
    }
}

#[test]
fn fragmented_frames_stop_at_failed_output() {
    use std::io::{BufReader, Cursor};
    let line = "{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":\"글😀\"}\r\n";
    for cap in 1..=line.len() {
        let mut server = Server {
            phase: Phase::New,
            workspace: None,
            reader: None,
            edit: None,
            template: None,
            output: None,
            published: false,
        };
        let mut out = Vec::new();
        let bytes = line.repeat(4);
        let input = || BufReader::with_capacity(cap, Cursor::new(bytes.as_bytes()));
        pump(&mut server, input(), &mut out).unwrap();
        let size = out.len() / 4;
        assert!(size > 4);
        assert_eq!(out, out[..size].repeat(4));
        assert_eq!(
            serde_json::from_slice::<Value>(&out[..size]).unwrap()["id"],
            "글😀"
        );
        for limit in [0, 1, size - 1, size, size + 1, size * 3] {
            let mut dst = vec![0; limit];
            let mut reader = input();
            assert!(pump(&mut server, &mut reader, dst.as_mut_slice()).is_err());
            assert_eq!(dst, &out[..limit]);
            assert_eq!(
                std::io::Seek::stream_position(&mut reader).unwrap() as usize,
                (limit / size + 1) * line.len()
            );
        }
    }
}
