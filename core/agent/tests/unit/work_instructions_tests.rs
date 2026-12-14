use super::*;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

fn tmp_dir(name: &str) -> PathBuf {
    let mut dir = std::env::temp_dir();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    dir.push(format!("timem_work_instructions_{name}_{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn work_instruction_mode_defaults_to_silent_and_accepts_sources() {
    let env = HashMap::new();
    assert_eq!(
        work_instruction_mode_from_sources(None, &env),
        WorkInstructionLoadMode::Silent
    );

    let mut env = HashMap::new();
    env.insert("TIMEM_WORK_INSTRUCTIONS".to_string(), "ask".to_string());
    assert_eq!(
        work_instruction_mode_from_sources(None, &env),
        WorkInstructionLoadMode::Ask
    );
    assert_eq!(
        work_instruction_mode_from_sources(Some("off"), &env),
        WorkInstructionLoadMode::Off
    );
}

#[test]
fn discovers_and_formats_agents_and_claude_context() {
    let dir = tmp_dir("format");
    fs::write(dir.join("AGENTS.md"), "Use focused tests.\n").unwrap();
    fs::write(dir.join("CLAUDE.md"), "Keep changes scoped.\n").unwrap();

    let context = load_work_instruction_context(&dir).unwrap().unwrap();
    assert_eq!(context.files.len(), 2);
    assert!(context.context.contains("work_directory_instructions"));
    assert!(context.context.contains("file=\"AGENTS.md\""));
    assert!(context.context.contains("file=\"CLAUDE.md\""));
    assert!(context
        .context
        .contains(&format!("directory=\"{}\"", dir.display())));
    assert!(context.context.contains("Use focused tests."));
    assert!(context.context.contains("Keep changes scoped."));

    let _ = fs::remove_dir_all(dir);
}

/// Builds one already-loaded instruction file, so the header rules can be
/// checked without touching the filesystem.
fn instruction_file(filename: &str, source: WorkInstructionSource) -> WorkInstructionFile {
    WorkInstructionFile {
        path: PathBuf::from(format!("/tmp/{filename}")),
        directory: PathBuf::from("/tmp"),
        filename: filename.to_string(),
        content: "Body".to_string(),
        source,
    }
}

#[test]
fn header_names_the_claude_md_scope_that_was_loaded() {
    let project = format_work_instruction_context(&[instruction_file(
        "CLAUDE.md",
        WorkInstructionSource::Project,
    )])
    .unwrap();
    assert!(project.contains("CLAUDE.md guidance (project-level) is injected below."));
    assert!(project.contains("also follow that CLAUDE.md guidance"));

    let user = format_work_instruction_context(&[instruction_file(
        "CLAUDE.md",
        WorkInstructionSource::Global,
    )])
    .unwrap();
    assert!(user.contains("CLAUDE.md guidance (user-level) is injected below."));

    let both = format_work_instruction_context(&[
        instruction_file("AGENTS.md", WorkInstructionSource::Project),
        instruction_file("CLAUDE.md", WorkInstructionSource::Project),
        instruction_file("CLAUDE.md", WorkInstructionSource::Global),
    ])
    .unwrap();
    assert!(both.contains("CLAUDE.md guidance (project-level and user-level) is injected below."));
}

#[test]
fn header_stays_silent_when_only_agents_md_was_loaded() {
    let context = format_work_instruction_context(&[instruction_file(
        "AGENTS.md",
        WorkInstructionSource::Project,
    )])
    .unwrap();
    assert!(context.contains("work_directory_instructions"));
    assert!(!context.contains("CLAUDE.md guidance"));
}

#[test]
fn load_report_is_structured_for_host_rendering() {
    let dir = tmp_dir("report");
    fs::write(dir.join("AGENTS.md"), "Run focused tests.\n").unwrap();

    let report = work_instruction_load_report(&dir);
    assert_eq!(report.status, WorkInstructionLoadStatus::Loaded);
    assert_eq!(report.directory, dir);
    assert_eq!(report.file_names, vec!["AGENTS.md".to_string()]);
    assert!(report
        .context
        .as_deref()
        .unwrap()
        .contains("Run focused tests."));
    assert_eq!(report.error, None);
    assert_eq!(
        report.message(),
        WorkInstructionLoadMessage {
            kind: WorkInstructionLoadMessageKind::Loaded,
            level: Some(HostStatusLevel::Info),
            directory: report.directory.clone(),
            file_names: vec!["AGENTS.md".to_string()],
            error: None,
        }
    );

    let _ = fs::remove_dir_all(report.directory);
}

#[test]
fn load_request_is_structured_for_host_confirmation() {
    let dir = tmp_dir("request");
    fs::write(dir.join("AGENTS.md"), "Run focused tests.\n").unwrap();
    fs::write(dir.join("CLAUDE.md"), "Keep edits scoped.\n").unwrap();

    let request = work_instruction_load_request(&dir).unwrap();
    assert_eq!(request.directory, dir);
    assert_eq!(
        request.file_names,
        vec!["AGENTS.md".to_string(), "CLAUDE.md".to_string()]
    );
    let debug = format!("{request:?}");
    for forbidden in ["是否加载", "跳过", "\x1b"] {
        assert!(
            !debug.contains(forbidden),
            "core load request leaked shell UI text {forbidden:?}: {debug}"
        );
    }

    let _ = fs::remove_dir_all(request.directory);
}

#[test]
fn missing_report_is_not_an_error() {
    let dir = tmp_dir("missing");
    let report = work_instruction_load_report(&dir);
    assert_eq!(report.status, WorkInstructionLoadStatus::NotFound);
    assert!(report.file_names.is_empty());
    assert_eq!(report.context, None);
    assert_eq!(report.error, None);
    assert_eq!(
        report.message().kind,
        WorkInstructionLoadMessageKind::NotFound
    );
    assert_eq!(report.message().level, None);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn missing_load_request_is_none() {
    let dir = tmp_dir("missing_request");
    assert_eq!(work_instruction_load_request(&dir), None);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn combines_additional_contexts_without_empty_sections() {
    assert_eq!(combine_additional_contexts([None, Some("  "), None]), None);
    assert_eq!(
        combine_additional_contexts([Some("work instructions"), None, Some("workspace")]),
        Some("work instructions\n\nworkspace".to_string())
    );
}

fn write_candidate(dir: &Path, relative: &str, body: &str) -> PathBuf {
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, body).unwrap();
    path
}

#[test]
fn discovers_ecosystem_candidates_in_stable_order() {
    // The work directory sits inside the instruction home so the ancestor
    // walk stops there and the shared temp root can never leak candidates.
    let home = tmp_dir("candidates_home");
    let dir = home.join("work");
    fs::create_dir_all(&dir).unwrap();
    let agents = write_candidate(&dir, "AGENTS.md", "agents rules\n");
    let claude = write_candidate(&dir, "CLAUDE.md", "claude rules\n");
    let nested_claude = write_candidate(&dir, ".claude/CLAUDE.md", "nested claude rules\n");
    let nested_codex = write_candidate(&dir, ".codex/AGENTS.md", "nested codex rules\n");
    let global_claude = write_candidate(&home, ".claude/CLAUDE.md", "global claude rules\n");
    let global_codex = write_candidate(&home, ".codex/AGENTS.md", "global codex rules\n");

    let candidates = discover_work_instruction_candidates(&dir, Some(&home));
    let paths: Vec<_> = candidates.iter().map(|c| c.path.clone()).collect();
    assert_eq!(
        paths,
        vec![
            agents.clone(),
            claude.clone(),
            nested_claude.clone(),
            nested_codex.clone(),
            global_claude.clone(),
            global_codex.clone(),
        ]
    );
    assert_eq!(
        candidates
            .iter()
            .map(|c| (c.filename.as_str(), c.source))
            .collect::<Vec<_>>(),
        vec![
            ("AGENTS.md", WorkInstructionSource::Project),
            ("CLAUDE.md", WorkInstructionSource::Project),
            ("CLAUDE.md", WorkInstructionSource::Project),
            ("AGENTS.md", WorkInstructionSource::Project),
            ("CLAUDE.md", WorkInstructionSource::Global),
            ("AGENTS.md", WorkInstructionSource::Global),
        ]
    );
    assert_eq!(WorkInstructionSource::Project.label(), "project");
    assert_eq!(WorkInstructionSource::Global.label(), "global");

    // Without a home, the global candidates are absent and the walk may
    // only add ancestors; the working-directory candidates keep their order.
    let without_home = discover_work_instruction_candidates(&dir, None);
    assert!(without_home
        .iter()
        .all(|c| c.source == WorkInstructionSource::Project));
    assert_eq!(
        without_home[..4]
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        vec![
            agents.clone(),
            claude.clone(),
            nested_claude.clone(),
            nested_codex.clone()
        ]
    );

    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn selection_none_keeps_everything_and_empty_selection_loads_nothing() {
    let dir = tmp_dir("selection_default");
    let home = tmp_dir("selection_default_home");
    write_candidate(&dir, "AGENTS.md", "agents rules\n");
    write_candidate(&home, ".claude/CLAUDE.md", "global claude rules\n");

    let default_context = load_work_instruction_context_selected(&dir, Some(&home), None)
        .unwrap()
        .unwrap();
    assert_eq!(default_context.files.len(), 2);
    assert!(default_context.context.contains("global claude rules"));

    let empty = BTreeSet::new();
    assert!(
        load_work_instruction_context_selected(&dir, Some(&home), Some(&empty))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        work_instruction_load_request_selected(&dir, Some(&home), Some(&empty)),
        None
    );
    let report = work_instruction_load_report_selected(&dir, Some(&home), Some(&empty));
    assert_eq!(report.status, WorkInstructionLoadStatus::NotFound);

    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn selection_filters_nested_and_global_candidates() {
    let dir = tmp_dir("selection_filter");
    let home = tmp_dir("selection_filter_home");
    write_candidate(&dir, "AGENTS.md", "agents rules\n");
    let nested_claude = write_candidate(&dir, ".claude/CLAUDE.md", "nested claude rules\n");
    let global_codex = write_candidate(&home, ".codex/AGENTS.md", "global codex rules\n");

    let selection = BTreeSet::from([
        nested_claude.display().to_string(),
        global_codex.display().to_string(),
    ]);
    let context = load_work_instruction_context_selected(&dir, Some(&home), Some(&selection))
        .unwrap()
        .unwrap();
    assert_eq!(context.files.len(), 2);
    assert!(context.context.contains("nested claude rules"));
    assert!(context.context.contains("global codex rules"));
    assert!(!context.context.contains("agents rules"));
    // The source attribute rides on the begin marker; dedupe markers stay
    // compatible for the compaction re-injection parser.
    assert!(context
        .context
        .contains("[BEGIN PROJECT INSTRUCTION file=\"CLAUDE.md\" directory=\""));
    assert!(context.context.contains("source=\"project\""));
    assert!(context.context.contains("source=\"global\""));

    let request =
        work_instruction_load_request_selected(&dir, Some(&home), Some(&selection)).unwrap();
    assert_eq!(request.directory, dir);
    assert_eq!(
        request.file_names,
        vec!["CLAUDE.md".to_string(), "AGENTS.md".to_string()]
    );

    let report = work_instruction_load_report_selected(&dir, Some(&home), Some(&selection));
    assert_eq!(report.status, WorkInstructionLoadStatus::Loaded);
    assert_eq!(report.file_names, request.file_names);

    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn validate_selection_fails_closed_on_unknown_paths() {
    let dir = tmp_dir("validate");
    let home = tmp_dir("validate_home");
    let agents = write_candidate(&dir, "AGENTS.md", "agents rules\n");
    let global_claude = write_candidate(&home, ".claude/CLAUDE.md", "global claude rules\n");
    let stranger = write_candidate(&dir, "OTHER.md", "not a candidate\n");

    let valid = validate_work_instruction_selection(
        &dir,
        Some(&home),
        &[
            global_claude.display().to_string(),
            agents.display().to_string(),
        ],
    )
    .unwrap();
    assert_eq!(
        valid,
        BTreeSet::from([
            agents.display().to_string(),
            global_claude.display().to_string(),
        ])
    );

    for bad in [
        vec![stranger.display().to_string()],
        vec![dir.join("missing.md").display().to_string()],
        vec![String::from("   ")],
        vec![format!("{}/../escape.md", dir.display())],
    ] {
        assert_eq!(
            validate_work_instruction_selection(&dir, Some(&home), &bad),
            Err("work_instruction_selection_invalid".to_string())
        );
    }

    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn oversized_instruction_file_is_truncated_to_the_hard_cap() {
    let dir = tmp_dir("cap");
    let body = "a".repeat(WORK_INSTRUCTION_FILE_CONTENT_LIMIT + 4096);
    write_candidate(&dir, "AGENTS.md", &body);

    let context = load_work_instruction_context_selected(&dir, None, None)
        .unwrap()
        .unwrap();
    assert!(context.files[0].content.contains("\n... [truncated]"));
    assert!(context.files[0].content.len() <= WORK_INSTRUCTION_FILE_CONTENT_LIMIT + 32);
    assert!(context.context.len() <= WORK_INSTRUCTION_FILE_CONTENT_LIMIT + 512);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn instruction_home_from_env_prefers_the_explicit_override() {
    let previous = std::env::var("TIMEM_WORK_INSTRUCTION_HOME").ok();
    std::env::set_var(
        "TIMEM_WORK_INSTRUCTION_HOME",
        "/tmp/instruction-home-override",
    );
    assert_eq!(
        work_instruction_home_from_env(),
        Some(PathBuf::from("/tmp/instruction-home-override"))
    );
    std::env::remove_var("TIMEM_WORK_INSTRUCTION_HOME");
    let fallback = work_instruction_home_from_env();
    std::env::remove_var("TIMEM_WORK_INSTRUCTION_HOME");
    assert_ne!(
        fallback,
        Some(PathBuf::from("/tmp/instruction-home-override"))
    );
    if let Some(value) = previous {
        std::env::set_var("TIMEM_WORK_INSTRUCTION_HOME", value);
    }
}

#[test]
fn ancestor_instruction_files_are_discovered_nearest_first_and_stop_at_home() {
    let home = tmp_dir("ancestors_home");
    let repo = home.join("mach").join("repo");
    let work = repo.join("crates").join("app");
    fs::create_dir_all(&work).unwrap();
    let repo_agents = write_candidate(&repo, "AGENTS.md", "repo agents\n");
    let mach_claude = write_candidate(&home.join("mach"), "CLAUDE.md", "mach claude\n");
    // Nested ecosystem files in ancestors are working-directory-only.
    write_candidate(&repo, ".claude/CLAUDE.md", "nested must not load\n");
    // The home's plain files are not walked into; only its global candidates are.
    write_candidate(&home, "CLAUDE.md", "home plain must not load\n");
    let global_claude = write_candidate(&home, ".claude/CLAUDE.md", "global claude\n");
    let work_agents = write_candidate(&work, "AGENTS.md", "work agents\n");

    let candidates = discover_work_instruction_candidates(&work, Some(&home));
    let paths: Vec<_> = candidates.iter().map(|c| c.path.clone()).collect();
    assert_eq!(
        paths,
        vec![work_agents, repo_agents, mach_claude, global_claude,],
        "nearest ancestor first, then global"
    );
    assert!(candidates[..3]
        .iter()
        .all(|c| c.source == WorkInstructionSource::Project));

    let report = work_instruction_load_report_selected(&work, Some(&home), None);
    assert_eq!(report.status, WorkInstructionLoadStatus::Loaded);
    let context = report.context.unwrap();
    let work_pos = context.find("work agents").unwrap();
    let repo_pos = context.find("repo agents").unwrap();
    let mach_pos = context.find("mach claude").unwrap();
    assert!(work_pos < repo_pos && repo_pos < mach_pos);
    assert!(!context.contains("must not load"));
    assert!(context.contains(&format!("directory=\"{}\"", repo.display())));

    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn one_unreadable_file_keeps_the_others_and_surfaces_the_error() {
    let home = tmp_dir("unreadable_home");
    let work = home.join("work");
    fs::create_dir_all(&work).unwrap();
    let good = write_candidate(&work, "AGENTS.md", "good rules\n");
    // A present but unreadable file, like a save that lost its permissions
    // or an editor racing a read. `is_file()` still accepts it as a candidate.
    let unreadable = write_candidate(&work, "CLAUDE.md", "secret rules\n");
    let mut permissions = fs::metadata(&unreadable).unwrap().permissions();
    assert!(!permissions.readonly());
    permissions.set_mode(0o000);
    fs::set_permissions(&unreadable, permissions).unwrap();
    assert!(unreadable.is_file(), "fixture must be a file candidate");

    let report = work_instruction_load_report_selected(&work, Some(&home), None);
    assert_eq!(
        report.status,
        WorkInstructionLoadStatus::Loaded,
        "a single unreadable file must not fail the whole load"
    );
    assert_eq!(report.file_names, vec!["AGENTS.md".to_string()]);
    let error = report.error.expect("the unreadable file is reported");
    assert!(error.contains("read_work_instruction_failed"), "{error}");
    let context = report.context.unwrap();
    assert!(context.contains("good rules"));
    assert!(context.contains("could not be read"), "{context}");
    assert!(context.contains("CLAUDE.md"), "{context}");
    assert!(!context.contains("[END PROJECT INSTRUCTION file=\"CLAUDE.md\"]"));

    // Every candidate unreadable is still a hard failure, never a fake
    // success with an empty block.
    let _ = fs::remove_file(&good);
    let report = work_instruction_load_report_selected(&work, Some(&home), None);
    assert_eq!(report.status, WorkInstructionLoadStatus::Failed);
    assert!(report.error.is_some());
    assert!(report.context.is_none());

    let mut permissions = fs::metadata(&unreadable).unwrap().permissions();
    permissions.set_mode(0o644);
    let _ = fs::set_permissions(&unreadable, permissions);
    let _ = fs::remove_dir_all(home);
}
