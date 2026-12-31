use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const GUIDE: &str = include_str!(
    "../../../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md"
);

const REQUEST: &str = "请按下面的指南，帮我为这台电脑上的 Codex 构建代理。";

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
    publish(&mem, NAME)
}

// Keep unmodified shipped guides intact; fall back only to the fixed slots
// below, never a user-chosen path.
const LEGACY_GUIDES: [(u64, [u8; 32]); 4] = [
    (
        12_875,
        [
            0xa6, 0xe8, 0x43, 0x2f, 0x6c, 0x1e, 0x16, 0x16, 0xd4, 0xfa, 0x7f, 0x5c, 0x6c, 0x7d,
            0x85, 0xba, 0x73, 0xfc, 0x0b, 0x91, 0xf4, 0xc2, 0xf2, 0xdc, 0x37, 0x99, 0x20, 0xa4,
            0x53, 0xe1, 0x4e, 0x2d,
        ],
    ),
    // Guide shipped at cf72daf6.
    (
        11_107,
        [
            0x07, 0x30, 0xd0, 0x19, 0xff, 0x91, 0xcf, 0xb5, 0x40, 0xf8, 0x55, 0x57, 0x7f, 0x24,
            0xe2, 0x92, 0x4f, 0xa5, 0x54, 0x52, 0x1a, 0x0e, 0x7d, 0xd4, 0xff, 0x5c, 0xe2, 0xa1,
            0xee, 0x40, 0xd1, 0x02,
        ],
    ),
    // Guide shipped at ccdcfca4.
    (
        11_432,
        [
            0x36, 0x85, 0x87, 0xd8, 0x6e, 0x50, 0xfe, 0x5b, 0xb5, 0x80, 0x9e, 0xc3, 0xad, 0x2b,
            0x42, 0x44, 0x15, 0x9c, 0xf3, 0x67, 0xc9, 0x88, 0xc2, 0x85, 0x99, 0x34, 0x4e, 0xc6,
            0xd7, 0x24, 0x11, 0xa1,
        ],
    ),
    // Guide shipped at cbb85459.
    (
        16_979,
        [
            0xf3, 0xf0, 0xaa, 0x46, 0x70, 0xe9, 0x25, 0xcd, 0x29, 0x33, 0xc2, 0x50, 0xe0, 0xbf,
            0xa2, 0xd9, 0xbc, 0xc6, 0xb5, 0xac, 0x5d, 0x5d, 0xed, 0x05, 0x14, 0x06, 0x41, 0x51,
            0x90, 0x4a, 0x72, 0x44,
        ],
    ),
];

fn publish(mem: &Path, name: &str) -> io::Result<PathBuf> {
    let path = mem.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta)
            if meta.is_file()
                && (meta.len() == GUIDE.len() as u64
                    || LEGACY_GUIDES.iter().any(|(len, _)| meta.len() == *len)) =>
        {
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
                let max_len = LEGACY_GUIDES
                    .iter()
                    .map(|(len, _)| *len)
                    .fold(GUIDE.len() as u64, u64::max);
                file.take(max_len + 1).read_to_end(&mut contents)?;
                if contents == GUIDE.as_bytes() {
                    return Ok(path);
                }
                let next = match name {
                    NAME => Some("timem-codex-guide-v2.md"),
                    "timem-codex-guide-v2.md" => Some("timem-codex-guide-v3.md"),
                    "timem-codex-guide-v3.md" => Some("timem-codex-guide-v4.md"),
                    "timem-codex-guide-v4.md" => Some("timem-codex-guide-v5.md"),
                    _ => None,
                };
                if let Some(next) = next.filter(|_| {
                    LEGACY_GUIDES.iter().any(|(len, expected)| {
                        contents.len() as u64 == *len
                            && ring::digest::digest(&ring::digest::SHA256, &contents).as_ref()
                                == expected.as_slice()
                    })
                }) {
                    return publish(mem, next);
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
        Ok(path) => eprintln!(
            "请按「{}」里的指引，帮我为这台电脑上的 Codex 构建代理。",
            crate::server::windows_verbatim_path_for_user_display(&path)
        ),
        Err(error) => eprintln!(
            "[codex_guide_unavailable] {error}; run timem --codex-guide for the embedded guide."
        ),
    }
}
