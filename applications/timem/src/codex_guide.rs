use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const GUIDE: &str = include_str!(
    "../../../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md"
);

const REQUEST: &str =
    "请按下面的指南，帮我把这台电脑上已有的 Codex 接到 Timem，并验证能正常聊天和使用工具。";

pub fn print() {
    print!("{REQUEST}\n\n{GUIDE}");
}

const NAME: &str = "timem-codex-guide.md";

fn materialize(mem: &Path) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(mem)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "MEM is not a directory",
        ));
    }
    let mem = fs::canonicalize(mem)?;
    let path = mem.join(NAME);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() == GUIDE.len() as u64 => {
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
            }
            let file = options.open(&path)?;
            if file.metadata()?.is_file() {
                let mut contents = Vec::new();
                file.take(GUIDE.len() as u64 + 1)
                    .read_to_end(&mut contents)?;
                if contents == GUIDE.as_bytes() {
                    return Ok(path);
                }
            }
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Bounded staging slots let a subsequent start recover from an
            // interrupted write without touching unidentified files.
            let (stage, mut file) = (0..4)
                .map(|slot| mem.join(format!(".timem-codex-guide.stage-{slot}")))
                .find_map(|stage| {
                    match fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&stage)
                    {
                        Ok(file) => Some(Ok((stage, file))),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                        Err(error) => Some(Err(error)),
                    }
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "guide staging paths are occupied",
                    )
                })??;
            let written = file
                .write_all(GUIDE.as_bytes())
                .and_then(|()| file.sync_all());
            drop(file);
            let published = written.and_then(|()| fs::hard_link(&stage, &path));
            let cleanup = fs::remove_file(stage);
            published?;
            cleanup?;
            return Ok(path);
        }
        Err(error) => return Err(error),
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "guide path is occupied",
    ))
}

pub(crate) fn prepare(mem: &Path) -> io::Result<String> {
    let path = materialize(mem)?;
    path.into_os_string()
        .into_string()
        .ok()
        .filter(|path| {
            !path
                .chars()
                .any(|c| c.is_control() || matches!(c, '「' | '」'))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "guide path cannot be displayed safely",
            )
        })
}

pub(crate) fn print_startup_hint(mem: &Path) {
    match prepare(mem) {
        Ok(path) => eprintln!("请按「{}」里的指引，帮我把这台电脑上已有的 Codex 接到 Timem，并验证能正常聊天和使用工具。", crate::server::windows_verbatim_path_for_user_display(&path)),
        Err(error) => eprintln!("[codex_guide_unavailable] {error}; run timem --codex-guide for the embedded guide."),
    }
}
