//! No untrusted filenames cross this boundary. Reads inherit a seekable
//! read-only handle. Generation receives a length-delimited frame.
#![forbid(unsafe_code)]
use std::{
    fs::File,
    io::{self, BufWriter, Read, Seek, Write},
};
mod audit;
mod compose;
mod edit;
mod geometry;
mod mcp;
mod ole;
mod projection;
mod ranges;
mod search;
mod session;
mod structure;
mod text;
mod typography;
mod visual;
mod workspace;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MIB: usize = 1024 * 1024;

#[cfg(windows)]
fn source(handle: impl std::os::windows::io::AsHandle) -> Result<File> {
    Ok(File::from(handle.as_handle().try_clone_to_owned()?))
}
#[cfg(unix)]
fn source(handle: impl std::os::fd::AsFd) -> Result<File> {
    Ok(File::from(handle.as_fd().try_clone_to_owned()?))
}

fn read_document(
    mut f: File,
    output: &mut impl Write,
    outline: &mut structure::Outline,
) -> Result<()> {
    let info = f.metadata()?;
    if !info.is_file() || info.len() > 512 * MIB as u64 {
        return Err("input".into());
    }
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)?;
    f.rewind()?;
    if magic.starts_with(b"PK\x03\x04") {
        text::inspect(f, output, outline)?
    } else if magic == [208, 207, 17, 224, 161, 177, 26, 225] {
        ole::extract(f, output, outline)?
    } else {
        return Err("unsupported".into());
    }
    Ok(())
}

// Probe one byte past the bound. A valid JSON prefix padded to the limit
// must not conceal another request or garbage after the artificial EOF.
fn bounded_input(input: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("input".into());
    }
    Ok(bytes)
}

#[test]
fn bounded_input_rejects_invisible_suffixes() {
    for limit in [2, 32, 192 * 1024, 24 * MIB] {
        let mut input = b"{}".to_vec();
        input.resize(limit, b' ');
        assert_eq!(bounded_input(input.as_slice(), limit).unwrap(), input);
        for suffix in [b' ', b'{', 0, 255] {
            input.push(suffix);
            assert!(bounded_input(input.as_slice(), limit).is_err());
            input.pop();
        }
    }
}

fn execute() -> Result<()> {
    let mut output = BufWriter::with_capacity(65536, io::stdout().lock());
    match std::env::args().nth(1).as_deref() {
        Some("oneshot") => workspace::oneshot(&mut output)?,
        Some("mcp") => mcp::serve(io::stdin().lock(), &mut output)?,
        Some("read") => read_document(source(io::stdin())?, &mut output, &mut Default::default())?,
        // Private worker protocol. The third standard handle is an inherited
        // read-only document. Stdin carries queries, stdout carries the JSON
        // result. Never print diagnostics to the document handle.
        Some("session") => session::serve(source(io::stderr())?, io::stdin().lock(), &mut output)?,
        Some("inspect-style") => {
            // Only the authorized read-only handle can supply the template.
            let _ = bounded_input(io::stdin().lock(), 192 * 1024)?;
            serde_json::to_writer(&mut output, &typography::inspect(source(io::stderr())?)?)?;
        }
        Some("inspect") => {
            let file = source(io::stderr())?;
            let request = serde_json::from_slice(&bounded_input(io::stdin().lock(), 192 * 1024)?)?;
            search::run(file, request, &mut output)?;
        }
        Some("generate-file-v2") => {
            compose::write_file(io::stdin().lock(), source(io::stderr())?, &mut output)?
        }
        Some("style-json") => {
            serde_json::to_writer(&mut output, &typography::inspect(source(io::stdin())?)?)?
        }
        Some("compose-json") => {
            let mut args = std::env::args_os().skip(2);
            let template = match args.next() {
                None => None,
                Some(flag) if flag == "--template" => {
                    let path = std::path::PathBuf::from(args.next().ok_or("path")?);
                    if !path.is_absolute() || !path.is_file() || args.next().is_some() {
                        return Err("template".into());
                    }
                    Some(typography::inspect(File::open(path)?)?)
                }
                _ => return Err("option".into()),
            };
            compose::standalone(io::stdin().lock(), &mut output, template.as_ref())?
        }
        Some("generate-v2") => compose::write(io::stdin().lock(), &mut output)?,
        _ => return Err("operation".into()),
    }
    output.flush()?;
    Ok(())
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(e) = execute() {
        if std::env::args().nth(1).as_deref() == Some("session") && e.to_string() == "session limit"
        {
            std::process::exit(23);
        }
        if matches!(
            std::env::args().nth(1).as_deref(),
            Some("generate-v2" | "generate-file-v2")
        ) {
            // Process status is the only failure channel. In file mode stderr is the spool.
            std::process::exit(match e.to_string().as_str() {
                "unknown image" => 26,
                "binding" | "bindings" => 27,
                "picture" => 28,
                "width" => 29,
                "blocks" => 30,
                _ => 1,
            })
        }
        if matches!(
            std::env::args().nth(1).as_deref(),
            Some("inspect" | "inspect-style" | "session")
        ) {
            std::process::exit(match e.to_string().as_str() {
                "protected" | "signed" => 24,
                "index limits" | "expansion limits" | "event too long" | "paragraph size"
                | "record size" | "section count" | "depth" => 25,
                _ => 1,
            })
        }
        if e.to_string() == "protected" || e.to_string() == "signed" {
            eprintln!("PROTECTED")
        } else {
            eprintln!("INVALID_DOCUMENT")
        }
        std::process::exit(1)
    }
}
