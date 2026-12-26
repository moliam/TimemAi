//! The current-process image binding: a caller re-running its own CLI must get
//! the image this process started from, never a file an upgrade put in its place.
use super::*;

#[cfg(target_os = "linux")]
#[test]
fn current_process_image_is_the_own_proc_binding() {
    let image = current_process_image().expect("this process has a runnable image");
    let text = image.to_string_lossy();
    assert!(
        text.starts_with("/proc/") && text.ends_with("/exe"),
        "must be the own-image binding, got {text}"
    );
    // It must name this process, not a child or a path on disk.
    assert!(
        text.contains(&format!("/proc/{}/", std::process::id())),
        "must be bound to the own pid, got {text}"
    );
    // The kernel appends " (deleted)" once the file is unlinked; the raw link
    // never carries it, so the marker cannot leak into a shell command.
    assert!(!text.contains("(deleted)"), "{text}");
    // The binding stays a real file even though it is a symlink target.
    assert!(std::fs::metadata(&image).unwrap().is_file());
}

#[test]
fn current_process_image_is_absolute_and_never_empty() {
    // Every target must return a usable path or None; an empty or relative
    // value would be silently resolved against the command's cwd.
    match current_process_image() {
        Some(image) => {
            assert!(image.is_absolute(), "{image:?}");
            assert!(
                image.file_name().is_some_and(|n| !n.is_empty()),
                "{image:?}"
            );
        }
        None => {
            // Fail closed is a valid answer on a target that cannot prove it.
        }
    }
}
