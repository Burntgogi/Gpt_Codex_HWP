//! Optional local nine-tool server. Only the operator may grant a workspace.
//! A bare "mcp" or a missing directory never grants access to the host.
use crate::{compose, edit, projection, search, session, visual, Result, MIB};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use zip::ZipArchive;

const SCHEMAS: &str = include_str!("../examples/oneshot-tool-schemas.json");
const LIMIT: usize = 512 * MIB;
const MAX_REPLY: usize = 8 * MIB;
// MCP clients may consume either the text blocks or structuredContent.
// Compact JSON has no raw control characters. Embedding it as text escapes
// each backslash and quote once more. Check both copies before publishing.
fn check_reply(details: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(details)?;
    let budget = MAX_REPLY - 65536;
    if bytes.len() > budget / 2
        || (bytes.len() > budget / 3
            && 2 * bytes.len() + bytes.iter().filter(|&&b| matches!(b, b'"' | b'\\')).count()
                > budget)
    {
        return Err("RESPONSE_TOO_LARGE".into());
    }
    Ok(())
}
fn reply(summary: &str, details: Value, failed: bool) -> Value {
    let mut result =
        json!({"isError":failed,"content":[{"type":"text","text":summary},{"type":"text"}]});
    result["content"][1]["text"] = Value::String(details.to_string());
    result["structuredContent"] = details;
    result
}
fn str_field<'a>(a: &'a Value, key: &str) -> Result<&'a str> {
    a[key].as_str().ok_or_else(|| "INVALID_ARGUMENTS".into())
}
fn on(a: &Value, k: &str) -> bool {
    a[k] == true
}
fn valid(v: &Value, s: &Value) -> bool {
    if let Some(choices) = s["anyOf"].as_array() {
        return choices.iter().any(|c| valid(v, c));
    }
    if s.get("const").is_some_and(|x| x != v)
        || s["enum"].as_array().is_some_and(|xs| !xs.contains(v))
    {
        return false;
    }
    match s["type"].as_str() {
        Some("string") => v.as_str().is_some_and(|x| {
            let n = x.chars().count() as u64;
            n >= s["minLength"].as_u64().unwrap_or(0)
                && n <= s["maxLength"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("number" | "integer") => v.as_f64().is_some_and(|n| {
            (s["type"] != "integer" || n.fract() == 0.)
                && n >= s["minimum"].as_f64().unwrap_or(f64::MIN)
                && n <= s["maximum"].as_f64().unwrap_or(f64::MAX)
        }),
        Some("array") => v.as_array().is_some_and(|xs| {
            let n = xs.len() as u64;
            n >= s["minItems"].as_u64().unwrap_or(0)
                && n <= s["maxItems"].as_u64().unwrap_or(u64::MAX)
                && xs.iter().all(|x| valid(x, &s["items"]))
        }),
        Some("boolean") => v.is_boolean(),
        Some("object") => v.as_object().is_some_and(|map| {
            s["required"].as_array().is_none_or(|keys| {
                keys.iter()
                    .all(|k| map.contains_key(k.as_str().unwrap_or("")))
            }) && map.iter().all(|(k, x)| {
                if let Some(schema) = s["properties"].get(k) {
                    valid(x, schema)
                } else {
                    s["additionalProperties"].is_object() && valid(x, &s["additionalProperties"])
                }
            })
        }),
        _ => false,
    }
}
fn label(name: &str) -> &'static str {
    match name{
        "hwp_read"=>"HWP·HWPX 본문 또는 Markdown을 읽고, 검색하거나 파일로 내보냅니다. text_only에서 ranges(UTF-16 합계 64000), structure, search_from을 지원합니다. pages는 명시적 쪽 나눔 기준입니다.",
        "hwp_detect_format"=>"파일을 읽어 한글 형식을 식별합니다.",
        "hwp_validate"=>"HWPX의 본문·패키지·ZIP 항목 CRC를 검사합니다.",
        "hwp_generate_hwpx"=>"표, 제목, 수식, {{image:id}}, {{table:id}}, {{section}}, {{field:이름|안내}}, {{list:1}} 항목, {{keep}} 문단, 문장{{footnote:각주}}, 문장{{endnote:미주}}를 HWPX로 저장합니다.",
        "hwp_patch_document"=>"수정한 Markdown으로 HWPX 사본을 만듭니다.",
        "hwp_fill_form"=>"원본을 유지하고 서식 필드를 채운 HWPX를 만듭니다.",
        "hwp_insert_image"=>"지정한 문단에 그림을 삽입한 HWPX 사본을 만듭니다.",
        "hwp_create_svg_asset"=>"로컬 SVG 그림과 선택적 PNG를 만듭니다.",
        "hwp_render_preview"=>"문서 내용을 확인할 SVG 미리보기를 만듭니다.",
        _=>"한글 문서 도구",
    }
}

struct Cached {
    key: String,
    source: String,
    format: String,
    plain: bool,
    time: Instant,
    data: CachedData,
}
enum CachedData {
    Text(String),
    Index(Box<session::Reader>),
}

pub struct Workspace {
    directory: PathBuf,
    canonical: PathBuf,
    schemas: Value,
    cache: Option<Cached>,
    #[cfg(test)]
    fail_write_after: std::cell::Cell<Option<usize>>,
}
// Inspect the original spelling before Path components can normalize separators.
// Windows canonicalize also emits the local extended-length drive prefix.
fn network_or_device(path: &Path) -> bool {
    #[cfg(windows)]
    if matches!(
        path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::VerbatimDisk(_))
    ) {
        return false;
    }
    matches!(
        path.as_os_str().as_encoded_bytes(),
        [b'/' | b'\\', b'/' | b'\\', ..]
    )
}

#[cfg(test)]
thread_local! {
    static FS_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
fn safe_leaf(s: &str) -> bool {
    if s.is_empty()
        || s.contains([':', '\\', '/', '\0'])
        || s.ends_with([' ', '.'])
        || s.chars().any(char::is_control)
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !(stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}
fn suffix(path: &Path, ext: &str) -> Result<()> {
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case(ext))
    {
        return Err("INVALID_OUTPUT_EXTENSION".into());
    }
    Ok(())
}
impl Workspace {
    pub fn new(directory: &Path) -> Result<Self> {
        if network_or_device(directory) {
            return Err("INVALID_ROOT".into());
        }
        Self::open_root(directory)
    }
    fn open_root(directory: &Path) -> Result<Self> {
        #[cfg(test)]
        FS_ENTRIES.set(FS_ENTRIES.get() + 1);
        if !directory.is_absolute()
            || directory.parent().is_none()
            || !directory.is_dir()
            || link(&directory.symlink_metadata()?)
        {
            return Err("INVALID_ROOT".into());
        }
        let canonical = directory.canonicalize()?;
        if network_or_device(&canonical) || canonical.parent().is_none() {
            return Err("INVALID_ROOT".into());
        }
        let mut schemas: Value = serde_json::from_str(SCHEMAS)?;
        let mut schemas = schemas["tools"].take();
        schemas["hwp_read"]["properties"]["large_images"] =
            json!({"type":"boolean","description":"HWPX 그림 추출 합계 한도를 384MiB로 늘립니다."});
        schemas["hwp_read"]["properties"]["snapshot_fingerprint"] = json!({"type":"string","minLength":64,"maxLength":64,"description":"같은 세션에서 이전에 읽은 고정 본문을 다시 사용합니다. 현재 파일을 확인하지 않습니다. text_only와 reuse가 필요합니다."});
        let native = crate::mcp::read_tool();
        for key in ["ranges", "structure", "search_from"] {
            schemas["hwp_read"]["properties"][key] =
                native["inputSchema"]["properties"][key].clone();
        }
        schemas["hwp_read"]["properties"]["include_styles"] = json!({"type":"boolean"});
        schemas["hwp_validate"]["properties"]["layout_check"] = json!({"type":"boolean"});
        let generate = &mut schemas["hwp_generate_hwpx"]["properties"];
        generate["large_images"] = json!({"type":"boolean","description":"PNG 합계 한도를 64MiB에서 384MiB로 늘립니다. 전체 1억 화소 이내."});
        generate["layout"] = crate::mcp::write_tool()["inputSchema"]["properties"]["layout"].take();
        generate["template_path"] = json!({"type":"string","minLength":1});
        compose::extend_schema(generate);
        Ok(Self {
            directory: directory.into(),
            canonical,
            schemas,
            cache: None,
            #[cfg(test)]
            fail_write_after: std::cell::Cell::new(None),
        })
    }
    pub fn knows(&self, name: &str) -> bool {
        self.schemas.get(name).is_some()
    }
    pub fn tools(&self) -> Vec<Value> {
        self.schemas
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, schema)| {
                let mut schema = schema.clone();
                schema.as_object_mut().unwrap().remove("$schema");
                schema["additionalProperties"] = json!(false);
                json!({"name":name,"inputSchema":schema,"description":label(name)})
            })
            .collect()
    }
    // Reject absolute paths outside the grant, drive-relative names, traversal,
    // alternate streams and any symlink/junction in the supplied suffix.
    fn path(&self, name: &str, new: bool) -> Result<PathBuf> {
        let input = Path::new(name);
        if network_or_device(input) {
            return Err("PATH_DENIED".into());
        }
        self.resolve_local(input, new)
    }
    fn resolve_local(&self, input: &Path, new: bool) -> Result<PathBuf> {
        #[cfg(test)]
        FS_ENTRIES.set(FS_ENTRIES.get() + 1);
        let tail = if input.is_absolute() {
            input
                .strip_prefix(&self.directory)
                .or_else(|_| input.strip_prefix(&self.canonical))
                .map_err(|_| "PATH_DENIED")?
        } else {
            input
        };
        let mut path = self.directory.clone();
        let mut parts = tail.components().peekable();
        if parts.peek().is_none() {
            return Err("PATH_DENIED".into());
        }
        while let Some(part) = parts.next() {
            let Component::Normal(leaf) = part else {
                return Err("PATH_DENIED".into());
            };
            if !safe_leaf(leaf.to_str().ok_or("PATH_DENIED")?) {
                return Err("PATH_DENIED".into());
            }
            path.push(leaf);
            if new && parts.peek().is_none() {
                if path.symlink_metadata().is_ok() {
                    return Err("OUTPUT_EXISTS".into());
                }
                if !path
                    .parent()
                    .ok_or("PATH_DENIED")?
                    .canonicalize()?
                    .starts_with(&self.canonical)
                {
                    return Err("PATH_DENIED".into());
                }
                return Ok(path);
            }
            let meta = path.symlink_metadata().map_err(|_| "INPUT_NOT_FOUND")?;
            if link(&meta) || parts.peek().is_some() && !meta.is_dir() {
                return Err("PATH_DENIED".into());
            }
        }
        if !path.canonicalize()?.starts_with(&self.canonical) {
            return Err("PATH_DENIED".into());
        }
        Ok(path)
    }
    fn source(&self, name: &str, max: usize) -> Result<File> {
        let p = self.path(name, false)?;
        if !p.is_file() {
            return Err("INPUT_NOT_FOUND".into());
        }
        let file = File::open(&p)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > max as u64 {
            return Err("DOCUMENT_LIMIT".into());
        }
        if self.path(name, false)? != p
            || same_file::Handle::from_file(file.try_clone()?)? != same_file::Handle::from_path(&p)?
        {
            return Err("SOURCE_CHANGED".into());
        }
        Ok(file)
    }
    fn target(&self, v: &Value, key: &str, ext: &str) -> Result<PathBuf> {
        let p = self.path(str_field(v, key)?, true)?;
        suffix(&p, ext)?;
        Ok(p)
    }
    fn stage(&self, p: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
        let mut file = NamedTempFile::new_in(p.parent().ok_or("PATH_DENIED")?)?;
        #[cfg(test)]
        let mut writer = tests::FaultWriter {
            file: &mut file,
            remaining: &self.fail_write_after,
        };
        #[cfg(not(test))]
        let writer = &mut file;
        writer.write_all(bytes)?;
        Ok(file)
    }
    fn publish(&self, files: Vec<(PathBuf, NamedTempFile)>) -> Result<()> {
        let mut created = Vec::new();
        for (path, tmp) in files {
            let save = || -> Result<same_file::Handle> {
                self.path(path.to_str().ok_or("PATH_DENIED")?, true)?;
                tmp.as_file().sync_all()?;
                let handle = same_file::Handle::from_file(tmp.as_file().try_clone()?)?;
                tmp.persist_noclobber(&path)
                    .map_err(|_| "OUTPUT_UNAVAILABLE")?;
                Ok(handle)
            };
            match save() {
                Ok(handle) => created.push((path, handle)),
                Err(e) => {
                    for (name, handle) in created {
                        if same_file::Handle::from_path(&name)
                            .is_ok_and(|current| current == handle)
                        {
                            let _ = fs::remove_file(name);
                        }
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }
    fn png(&self, path: &str) -> Result<Vec<u8>> {
        let file = self.source(path, 25 * MIB)?;
        let raw = crate::bounded_input(file, 25 * MIB)?;
        if Path::new(path)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("svg"))
        {
            if raw.len() > MIB {
                return Err("IMAGE_TOO_LARGE".into());
            }
            return visual::rasterize(&raw);
        }
        compose::normalize_png(&raw)
    }
    fn generate(&self, a: &Value) -> Result<Value> {
        let path = self.target(a, "output_path", "hwpx")?;
        let mut images = Vec::new();
        for item in a["images"].as_array().into_iter().flatten() {
            images.push(json!({"id":item["id"],"width_mm":item["width_mm"].as_u64().unwrap_or(100),"jpeg":false}));
        }
        let mut layout = match a["preset"].as_str() {
            Some("official") => {
                json!({"font_pt":12,"margin_mm":20,"line_spacing":160,"align":"JUSTIFY"})
            }
            Some("notice") => json!({"font_pt":12,"margin_mm":18,"line_spacing":170}),
            Some("report") => json!({"font_pt":11,"margin_mm":20,"indent_pt":10,"after_pt":4}),
            Some("plan") => json!({"font_pt":11,"margin_mm":18,"after_pt":5}),
            Some("minutes") => json!({"font_pt":10.5,"line_spacing":150,"margin_mm":18}),
            _ => json!({}),
        };
        if let Some(explicit) = a["layout"].as_object() {
            if explicit.contains_key("margins_mm")
                || explicit.get("inherit_page") == Some(&Value::Bool(true))
            {
                layout.as_object_mut().unwrap().remove("margin_mm");
            }
            layout.as_object_mut().unwrap().extend(explicit.clone());
        }
        let template = a["template_path"]
            .as_str()
            .map(|p| crate::typography::inspect(self.source(p, LIMIT)?))
            .transpose()?;
        if let Some(profile) = &template {
            let inherited = serde_json::to_value(&profile.layout)?;
            for key in inherited.as_object().ok_or("layout")?.keys() {
                if a["layout"].get(key).is_none() {
                    layout.as_object_mut().unwrap().remove(key);
                }
            }
        }
        let doc = json!({"markdown":a["markdown"],"layout":layout,"images":images});
        let mut tmp = self.stage(&path, &[])?;
        compose::workspace_document(
            &doc,
            a,
            template.as_ref(),
            |i| self.png(str_field(&a["images"][i], "image_path")?),
            tmp.as_file_mut(),
        )?;
        if tmp.as_file().metadata()?.len() > LIMIT as u64 {
            return Err("OUTPUT_TOO_LARGE".into());
        }
        tmp.as_file_mut().rewind()?;
        let validation = validate(tmp.reopen()?)?;
        let mut files = Vec::new();
        let mut result = json!({"output_path":path,"image_count":images.len(),"validation":validation,
            "font_normalization":{"changed":false,"changed_reference_count":0}});
        if a.get("preview_svg_path").is_some() {
            let preview = self.target(a, "preview_svg_path", "svg")?;
            let (svg, info) = visual::preview(
                tmp.reopen()?,
                &json!({"file_path":path,"output_svg_path":preview}),
            )?;
            result["preview_svg_path"] = json!(preview);
            result["preview"] = info;
            files.push((preview.clone(), self.stage(&preview, &svg)?));
        }
        files.push((path, tmp));
        self.publish(files)?;
        Ok(result)
    }

    fn export_images(
        &self,
        file: &mut File,
        a: &Value,
        warnings: &mut Vec<Value>,
        files: &mut Vec<(PathBuf, NamedTempFile)>,
    ) -> Result<Vec<String>> {
        if projection::kind(file)? != "zip" {
            return Err("UNSUPPORTED_IMAGE_EXPORT".into());
        }
        let directory = a["output_dir"]
            .as_str()
            .map(|d| self.path(d, false))
            .transpose()?;
        if directory.as_ref().is_some_and(|d| !d.is_dir()) {
            return Err("PATH_DENIED".into());
        }
        if directory.is_none() {
            warnings.push(json!({"code":"IMAGES_NOT_WRITTEN","message":"output_dir not supplied"}))
        }
        file.rewind()?;
        crate::text::preflight(file)?;
        let mut archive = ZipArchive::new(file)?;
        let mut names = Vec::new();
        let mut budget = if on(a, "large_images") { 384 } else { 128 } * MIB;
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            let name = entry.name()?.into_owned();
            let Some(leaf) = name.strip_prefix("BinData/") else {
                continue;
            };
            if !safe_leaf(leaf)
                || !leaf.rsplit_once('.').is_some_and(|(_, e)| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp"
                    )
                })
            {
                continue;
            }
            if names.len() >= 256 || entry.size() > 25 * MIB as u64 {
                return Err("IMAGE_TOO_LARGE".into());
            }
            if let Some(dir) = &directory {
                let path = dir.join(leaf);
                self.path(path.to_str().ok_or("PATH_DENIED")?, true)?;
                let data = crate::bounded_input(entry, budget.min(25 * MIB))?;
                budget -= data.len();
                files.push((path.clone(), self.stage(&path, &data)?));
            }
            names.push(leaf.to_owned());
        }
        Ok(names)
    }
    fn read(&mut self, mut file: File, a: &Value, format: &str) -> Result<Value> {
        let plain = on(a, "text_only");
        let extract = a["extract_images"]
            .as_bool()
            .unwrap_or(a.get("output_dir").is_some());
        let export = a.get("markdown_output_path").is_some();
        let pages = a["pages"].as_str();
        let reuse = on(a, "reuse");
        let query = a["query"].as_str();
        if query.is_some() && a.get("queries").is_some() {
            return Err("INVALID_QUERY".into());
        }
        let terms = query
            .map(|q| json!([q]))
            .or_else(|| a.get("queries").cloned());
        let structure = on(a, "structure");
        let selected = terms.is_some() || a.get("ranges").is_some() || structure;
        if (!plain && (structure || a.get("ranges").is_some() || a.get("search_from").is_some()))
            || (terms.is_none() && a.get("search_from").is_some())
        {
            return Err("INVALID_TEXT_OPTIONS".into());
        }
        if plain && (extract || export || pages.is_some() || a.get("output_dir").is_some()) {
            return Err("INVALID_TEXT_OPTIONS".into());
        }
        if reuse
            && (!selected || extract || export || pages.is_some() || a.get("output_dir").is_some())
        {
            return Err("INVALID_REUSE_OPTIONS".into());
        }
        if format == "hwp" && pages.is_some() {
            return Err("UNSUPPORTED_PAGES".into());
        }
        let pinned = a["snapshot_fingerprint"].as_str();
        let before = file.metadata()?;
        let mut details = json!({"metadata":{"fileType":format},"assets":[]});
        let mut warnings = Vec::new();
        if format == "hwp" && !plain {
            warnings.push(json!({"code":"HWP_TEXT_PROJECTION","message":"HWP 5 reading order, without visual formatting"}))
        }
        if plain {
            details["backend"] = json!("rust")
        }
        if pages.is_some() {
            warnings.push(json!({"code":"EXPLICIT_PAGE_BREAKS_ONLY","message":"Only explicit page breaks are counted"}))
        }
        let mut files = Vec::new();
        let mut key = String::new();
        if let Some(fingerprint) = pinned {
            if !plain || !reuse || on(a, "include_styles") {
                return Err("INVALID_REUSE_OPTIONS".into());
            }
            let Some(c) = self.cache.as_ref().filter(|c| {
                c.plain
                    && c.key == fingerprint
                    && c.source == a["file_path"].as_str().unwrap_or("")
                    && c.time.elapsed() <= Duration::from_secs(30)
            }) else {
                return Err("SNAPSHOT_EXPIRED".into());
            };
            key = c.key.clone();
            details["metadata"]["fileType"] = json!(c.format);
            details["source_fingerprint"] = json!(key);
            details["snapshot"] = json!(true);
        } else if selected || export {
            file.rewind()?;
            let mut hasher = Sha256::new();
            if io::copy(&mut (&mut file).take(LIMIT as u64 + 1), &mut hasher)? != before.len() {
                return Err("SOURCE_CHANGED".into());
            }
            file.rewind()?;
            key = format!("{:x}", hasher.finalize());
            details["source_fingerprint"] = json!(key);
        }
        if a["reuse"] == false
            || self
                .cache
                .as_ref()
                .is_some_and(|c| c.time.elapsed() > Duration::from_secs(30))
        {
            self.cache = None
        }
        let hit = reuse
            && self
                .cache
                .as_ref()
                .is_some_and(|c| c.key == key && c.plain == plain);
        if pinned.is_some() && !hit {
            return Err("SNAPSHOT_EXPIRED".into());
        }
        if reuse {
            details["reused"] = json!(hit)
        }
        let mut body = None;
        if export || !selected {
            body = Some(projection::render(file.try_clone()?, plain, pages)?);
        }
        if selected {
            let mut args = json!({"queries":terms,"structure":structure});
            for k in ["ranges", "search_from"] {
                if let Some(v) = a.get(k) {
                    args[k] = v.clone();
                }
            }
            let outline_only = structure && a.get("ranges").is_none() && terms.is_none();
            if outline_only {
                args["ranges"] = json!([{"offset":0,"limit":2}]);
            }
            let req = serde_json::from_value(args)?;
            let mut result = Vec::new();
            if reuse {
                if !hit {
                    let data = if plain {
                        CachedData::Index(Box::new(session::Reader::standalone(file.try_clone()?)))
                    } else {
                        CachedData::Text(projection::markdown(file.try_clone()?)?)
                    };
                    self.cache = Some(Cached {
                        key,
                        source: String::new(),
                        format: format.to_owned(),
                        plain,
                        time: Instant::now(),
                        data,
                    })
                }
                let cache = self.cache.as_mut().ok_or("INVALID_REUSE_OPTIONS")?;
                cache.time = Instant::now();
                match &mut cache.data {
                    CachedData::Index(index) => index.query(req, &mut result)?,
                    CachedData::Text(text) => search::project(req, &mut result, None, |p, _| {
                        p.write_all(text.as_bytes())?;
                        Ok(())
                    })?,
                }
            } else if body.is_some() || pages.is_some() {
                let text = match &body {
                    Some(t) => t,
                    None => &projection::render(file.try_clone()?, plain, pages)?,
                };
                search::project(req, &mut result, None, |p, _| {
                    p.write_all(text.as_bytes())?;
                    Ok(())
                })?;
            } else if plain {
                search::project(req, &mut result, None, |p, outline| {
                    crate::read_document(file.try_clone()?, p, outline)
                })?;
            } else {
                search::project(req, &mut result, None, |p, _| {
                    projection::stream(file.try_clone()?, plain, p)
                })?;
            }
            let mut result: Value = serde_json::from_slice(&result)?;
            for k in ["units", "ranges", "structure", "omitted"] {
                if !(outline_only && k == "ranges") && result.get(k).is_some() {
                    details[k] = result[k].take();
                }
            }
            if query.is_some() {
                let hit = &result["results"][0];
                details[if plain { "text" } else { "markdown" }] = hit["excerpt"].clone();
                details["match_count"] = hit["match_count"].clone();
                details["matches_truncated"] = json!(hit["match_count"].as_u64().unwrap_or(0) > 1);
                if export {
                    details["markdown_is_excerpt"] = json!(true)
                }
            } else if terms.is_some() {
                details["results"] = result["results"].take()
            }
        }
        if let Some(text) = body {
            if export {
                let path = self.target(a, "markdown_output_path", "md")?;
                files.push((path.clone(), self.stage(&path, text.as_bytes())?));
                details["markdown_path"] = json!(path);
                details["markdown_bytes"] = json!(text.len());
                details["markdown_characters"] = json!(text.encode_utf16().count());
                details["markdown_truncated"] = json!(text.len() > MIB);
                details["recommended_chunk_characters"] = json!(64000);
            }
            if a.get("queries").is_none() && query.is_none() {
                if !export && text.len() > 3 * MIB {
                    return Err("RESPONSE_TOO_LARGE".into());
                }
                let end = if export {
                    text.floor_char_boundary(MIB.min(text.len()))
                } else {
                    text.len()
                };
                details[if plain { "text" } else { "markdown" }] = json!(&text[..end]);
            }
        }
        if format == "hwp" && (extract || on(a, "include_styles")) {
            let dir = a["output_dir"]
                .as_str()
                .map(|d| self.path(d, false))
                .transpose()?;
            if dir.as_ref().is_some_and(|d| !d.is_dir()) {
                return Err("PATH_DENIED".into());
            }
            file.rewind()?;
            let (meta, images) =
                crate::ole::inspect_hwp5(file.try_clone()?, extract && dir.is_some())?;
            if extract {
                let mut names = std::collections::BTreeSet::new();
                for pic in meta["pictures"].as_array().into_iter().flatten() {
                    if let Some(name) = pic["name"].as_str() {
                        names.insert(name);
                    }
                }
                details["assets"] = json!(names);
                if let Some(dir) = dir {
                    for (name, bytes) in images {
                        if !safe_leaf(&name) {
                            return Err("PATH_DENIED".into());
                        }
                        let dest = dir.join(name);
                        self.path(dest.to_str().ok_or("PATH_DENIED")?, true)?;
                        files.push((dest.clone(), self.stage(&dest, &bytes)?))
                    }
                } else {
                    warnings.push(json!({"code":"IMAGES_NOT_WRITTEN"}));
                }
            }
            details["hwp5"] = meta;
        } else {
            if on(a, "include_styles") {
                file.rewind()?;
                details["styles"] =
                    serde_json::to_value(crate::typography::inspect(file.try_clone()?)?)?;
            }
            if extract {
                details["assets"] =
                    json!(self.export_images(&mut file, a, &mut warnings, &mut files)?)
            }
        }
        details["warnings"] = json!(warnings);
        let after = file.metadata()?;
        if before.len() != after.len() || before.modified()? != after.modified()? {
            self.cache = None;
            return Err("SOURCE_CHANGED".into());
        }
        check_reply(&details)?;
        if reuse {
            let cache = self.cache.as_mut().ok_or("SNAPSHOT_EXPIRED")?;
            cache.source = str_field(a, "file_path")?.to_owned();
            cache.time = Instant::now();
        }
        self.publish(files)?;
        Ok(details)
    }
    fn dispatch(&mut self, name: &str, a: Value) -> Result<Value> {
        if !self.knows(name) || !valid(&a, &self.schemas[name]) {
            return Err("INVALID_ARGUMENTS".into());
        }
        if name == "hwp_generate_hwpx" {
            return self.generate(&a);
        }
        if name == "hwp_create_svg_asset" {
            let path = self.target(&a, "output_svg_path", "svg")?;
            let (svg, png, mut info) = visual::asset(&a)?;
            let mut files = vec![(path.clone(), self.stage(&path, &svg)?)];
            info["output_svg_path"] = json!(path);
            if let Some(data) = png {
                let out = self.target(&a, "output_png_path", "png")?;
                info["output_png_path"] = json!(out);
                files.push((out.clone(), self.stage(&out, &data)?));
            }
            self.publish(files)?;
            return Ok(info);
        }
        let supplied = str_field(&a, "file_path")?;
        let mut file = self.source(supplied, LIMIT)?;
        let container = projection::kind(&mut file)?;
        let format = match container {
            "zip" => "hwpx",
            "ole2" => "hwp",
            _ => "unknown",
        };
        match name {
            "hwp_read" => self.read(file, &a, format),
            "hwp_detect_format" => {
                let mut details = json!({"file_path":self.path(supplied,false)?,"file_size_bytes":file.metadata()?.len()});
                if container != "unknown" {
                    details["container_format"] = json!(container)
                }
                let kind = if format != "unknown"
                    && crate::read_document(file, &mut io::sink(), &mut Default::default()).is_ok()
                {
                    format
                } else {
                    "unknown"
                };
                Ok(json!({"format":kind,"details":details}))
            }
            "hwp_validate" => {
                let mut data=validate(file.try_clone()?).unwrap_or_else(|err|{
                    let message = err.to_string();
                    let code = match message.as_str() {
                        "METADATA_LIMIT"|"MISSING_ID"|"MISSING_TARGET"|"DUPLICATE_ID"|
                        "BROKEN_IMAGE_REFERENCE"|"BROKEN_STYLE_REFERENCE"|"FIELD_LIMIT"|
                        "UNPAIRED_FIELD"|"SECTION_COUNT"|"INVALID_ENTRY"|"DTD" => message.as_str(),
                        _=>"INVALID_HWPX",
                    };
                    json!({"ok":false,"entry_count":0,"issues":[{"code":code,"message":"Cannot validate HWPX package"}]})
                });
                if data["ok"] == true && on(&a, "layout_check") {
                    file.rewind()?;
                    let (_, mut preview) = visual::preview(
                        file,
                        &json!({"file_path":supplied,"output_svg_path":"check.svg"}),
                    )?;
                    if let Some(fields) = preview.as_object_mut() {
                        fields.remove("output_svg_path");
                    }
                    data["layout"] = preview;
                }
                data["file_path"] = json!(self.path(supplied, false)?);
                Ok(data)
            }
            "hwp_render_preview" => {
                let path = self.target(&a, "output_svg_path", "svg")?;
                let (svg, mut info) = visual::preview(file, &a)?;
                info["output_svg_path"] = json!(path);
                self.publish(vec![(path.clone(), self.stage(&path, &svg)?)])?;
                Ok(info)
            }
            "hwp_patch_document" | "hwp_fill_form" | "hwp_insert_image" => {
                let path = self.target(&a, "output_path", "hwpx")?;
                let picture = if name == "hwp_insert_image" {
                    Some(self.png(str_field(&a, "image_path")?)?)
                } else {
                    None
                };
                self.path(path.to_str().ok_or("PATH_DENIED")?, true)?;
                edit::legacy(file, name, &a, picture.as_deref(), &path)
            }
            _ => Err("TOOL_UNAVAILABLE".into()),
        }
    }
    pub fn execute(&mut self, name: &str, args: Value) -> Value {
        match self.dispatch(name, args) {
            Ok(details) => reply(label(name), details, false),
            Err(error) => {
                let reason = error.to_string();
                let code = match reason.as_str() {
                    "signed" | "protected" => "DOCUMENT_PROTECTED",
                    "query" | "query count" => "INVALID_QUERY",
                    "layout" => "INVALID_LAYOUT",
                    "image format" | "image boundary" | "animation" | "dimensions" => {
                        "INVALID_IMAGE"
                    }
                    s if !s.is_empty()
                        && s.len() < 80
                        && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') =>
                    {
                        s
                    }
                    _ => "INVALID_DOCUMENT",
                };
                reply(code, json!({"code":code}), true)
            }
        }
    }
}

fn validate(mut f: File) -> Result<Value> {
    f.rewind()?;
    crate::text::extract(&mut f, &mut io::sink())?;
    f.rewind()?;
    let mut zip = ZipArchive::new(f)?;
    let audit = crate::audit::inspect(&mut zip)?;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if entry.enclosed_name().is_none() || entry.is_symlink() {
            return Err("INVALID_ENTRY".into());
        }
        let n = entry.size();
        if io::copy(&mut entry.take(n + 1), &mut io::sink())? != n {
            return Err("INVALID_ENTRY".into());
        }
    }
    Ok(json!({"ok":true,"issues":audit,"entry_count":zip.len()}))
}

pub fn oneshot(out: &mut impl Write) -> Result<()> {
    let mut flags = std::env::args().skip(2);
    if flags.next().as_deref() != Some("--root") {
        return Err("root".into());
    }
    let mut workspace = Workspace::new(Path::new(&flags.next().ok_or("root")?))?;
    let mut target = None;
    let data = match flags.next().as_deref() {
        None => crate::bounded_input(io::stdin().lock(), 24 * MIB)?,
        Some("--request") => {
            let file = workspace.source(&flags.next().ok_or("request")?, 24 * MIB)?;
            if flags.next().as_deref() != Some("--response") {
                return Err("response".into());
            }
            let output = workspace.path(&flags.next().ok_or("response")?, true)?;
            suffix(&output, "json")?;
            if flags.next().is_some() {
                return Err("options".into());
            }
            target = Some(output);
            crate::bounded_input(file, 24 * MIB)?
        }
        _ => return Err("options".into()),
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Invoke {
        schema_version: u32,
        tool: String,
        arguments: Value,
    }
    let request: Invoke = serde_json::from_slice(&data)?;
    if request.schema_version != 1 {
        return Err("version".into());
    }
    let answer = workspace.execute(&request.tool, request.arguments);
    if let Some(path) = target {
        let data = serde_json::to_vec(&answer)?;
        workspace.publish(vec![(path.clone(), workspace.stage(&path, &data)?)])?;
    } else {
        serde_json::to_writer(&mut *out, &answer)?;
        out.flush()?;
    }
    if answer["isError"] == true {
        std::process::exit(1)
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_paths_rejected_before_filesystem_access() -> Result<()> {
        let root = tempfile::tempdir()?;
        FS_ENTRIES.set(0);
        let ws = Workspace::new(root.path())?;
        let local = ws.path("local.hwpx", true)?;
        fs::write(&local, b"local")?;
        assert_eq!(ws.path(local.to_str().unwrap(), false)?, local);
        assert_eq!(FS_ENTRIES.get(), 3);
        FS_ENTRIES.set(0);
        for bits in 0..16 {
            let [a, b, c, d] = [1, 2, 4, 8].map(|bit| if bits & bit == 0 { '/' } else { '\\' });
            for host in ["server", "한글", "127.0.0.1", ".", "?"] {
                let prefix = format!("{a}{b}{host}");
                for name in [
                    prefix.clone(),
                    format!("{prefix}{c}"),
                    format!("{prefix}{c}share{d}file.hwpx"),
                    format!("{prefix}{c}UNC{d}server{c}share{d}file.hwpx"),
                ] {
                    assert_eq!(
                        Workspace::new(Path::new(&name)).err().unwrap().to_string(),
                        "INVALID_ROOT",
                        "{name:?}"
                    );
                    for new in [false, true] {
                        assert_eq!(ws.path(&name, new).unwrap_err().to_string(), "PATH_DENIED");
                    }
                    assert_eq!(FS_ENTRIES.get(), 0, "{name:?}");
                }
            }
        }
        Ok(())
    }

    pub(super) struct FaultWriter<'a> {
        pub(super) file: &'a mut NamedTempFile,
        pub(super) remaining: &'a std::cell::Cell<Option<usize>>,
    }
    impl Write for FaultWriter<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let Some(left) = self.remaining.get() else {
                return self.file.write(bytes);
            };
            if left == 0 && !bytes.is_empty() {
                return Err(io::Error::other("injected stage write failure"));
            }
            let n = self.file.write(&bytes[..bytes.len().min(left)])?;
            self.remaining.set(Some(left - n));
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    #[test]
    fn mid_write_failure_releases_staged_files_and_allows_retry() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut ws = Workspace::new(root.path())?;
        let args = json!({"markdown":"원본 보존","output_path":"result.hwpx",
                          "preview_svg_path":"result.svg"});
        let generate = |ws: &mut Workspace| ws.dispatch("hwp_generate_hwpx", args.clone());
        generate(&mut ws)?;
        let doc = root.path().join("result.hwpx");
        let svg = root.path().join("result.svg");
        let expected = fs::read(&svg)?;
        assert!(expected.len() > 2);
        fs::remove_file(&doc)?;
        fs::remove_file(&svg)?;
        for cut in [0, 1, expected.len() / 2, expected.len() - 1] {
            ws.fail_write_after.set(Some(cut));
            let err = generate(&mut ws).unwrap_err();
            assert_eq!(err.to_string(), "injected stage write failure");
            assert_eq!(ws.fail_write_after.take(), Some(0));
            assert!(root.path().read_dir()?.next().is_none());
            generate(&mut ws)?;
            validate(File::open(&doc)?)?;
            assert_eq!(fs::read(&svg)?, expected);
            fs::remove_file(&doc)?;
            fs::remove_file(&svg)?;
            assert!(root.path().read_dir()?.next().is_none());
        }
        Ok(())
    }

    #[test]
    fn text_and_structured_results_share_the_wire_budget() {
        for token in ["a", "한", "\\", "\"", "\n", "\0", "😀"] {
            for len in [1, 1024, MIB, 2 * MIB] {
                let details = json!({"markdown":token.repeat(len)});
                let expected = check_reply(&details).is_ok();
                let envelope = reply("ok", details, false);
                let text = envelope["content"][1]["text"].as_str().unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(text).unwrap(),
                    envelope["structuredContent"]
                );
                assert_eq!(
                    expected,
                    serde_json::to_vec(&envelope).unwrap().len() <= MAX_REPLY - 65536
                );
            }
        }
    }
}
