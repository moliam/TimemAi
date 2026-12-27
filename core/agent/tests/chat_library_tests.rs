use agent_core::chat_library::{
    ChatLibrary, CreateFavoriteOutcome, FAVORITES_LIMIT_1_GB, FAVORITES_LIMIT_256_MB,
};
use agent_core::session_store::{
    new_stored_session, ChatHistoryRecord, ChatHistoryRole, SessionStore, StoredSessionProfile,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "timem_chat_library_{name}_{}_{}",
        now_ms(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

fn prepare() -> (PathBuf, SessionStore) {
    let root = temp_dir("store");
    let store = SessionStore::new(&root);
    let profile = StoredSessionProfile {
        model: "test".into(),
        api_protocol: "openai-compatible".into(),
        response_protocol: "json".into(),
    };
    for (id, name) in [("session_a", "Alpha"), ("session_b", "Beta")] {
        let session = new_stored_session(
            id,
            name,
            &root,
            profile.clone(),
            store.history_path_for_session(id),
        );
        store.upsert_session(&session).unwrap();
    }
    store
        .append_history_record(
            "session_a",
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "turn_a".into(),
                created_at_ms: 10,
                kind: None,
                command_id: None,
                delivery_state: None,
                mail_card: None,
                content: "请设计 local search".into(),
            },
        )
        .unwrap();
    store
        .append_history_record(
            "session_a",
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::Assistant,
                turn_id: "turn_a".into(),
                created_at_ms: 11,
                kind: None,
                command_id: None,
                delivery_state: None,
                mail_card: None,
                content: "Local Search 架构方案".into(),
            },
        )
        .unwrap();
    store
        .append_history_record(
            "session_b",
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::Assistant,
                turn_id: "turn_b".into(),
                created_at_ms: 20,
                kind: None,
                command_id: None,
                delivery_state: None,
                mail_card: None,
                content: "另一份 search 结果".into(),
            },
        )
        .unwrap();
    (root, store)
}

#[test]
fn search_is_case_insensitive_and_honors_session_scope() {
    let (root, store) = prepare();
    let library = ChatLibrary::new(&root);
    let all = library.search(&store, "LOCAL search", None, 50).unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|hit| hit.session_id == "session_a"));
    assert!(all.iter().any(|hit| hit.role == ChatHistoryRole::User));
    assert!(all.iter().any(|hit| hit.role == ChatHistoryRole::Assistant));
    let scoped = library
        .search(&store, "search", Some("session_b"), 50)
        .unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].turn_id, "turn_b");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn favorite_creation_is_idempotent_and_search_reports_state() {
    let (root, store) = prepare();
    let library = ChatLibrary::new(&root);
    let CreateFavoriteOutcome::Created {
        favorite: first, ..
    } = library
        .create_favorite(&store, "session_a", "turn_a")
        .unwrap()
    else {
        panic!("favorite should be created")
    };
    let CreateFavoriteOutcome::Created {
        favorite: second, ..
    } = library
        .create_favorite(&store, "session_a", "turn_a")
        .unwrap()
    else {
        panic!("duplicate should return existing favorite")
    };
    assert_eq!(first.id, second.id);
    assert_eq!(library.list_favorites().unwrap().len(), 1);
    let hits = library.search(&store, "架构", None, 50).unwrap();
    assert_eq!(hits[0].favorite_id.as_deref(), Some(first.id.as_str()));
    library.delete_favorite(&first.id).unwrap();
    assert!(library.list_favorites().unwrap().is_empty());
    let hits = library.search(&store, "架构", None, 50).unwrap();
    assert!(hits[0].favorite_id.is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn favorite_uses_server_history_content_not_client_text() {
    let (root, store) = prepare();
    let library = ChatLibrary::new(&root);
    let CreateFavoriteOutcome::Created { favorite, .. } = library
        .create_favorite(&store, "session_a", "turn_a")
        .unwrap()
    else {
        panic!("favorite should be created")
    };
    assert_eq!(favorite.content_snapshot, "Local Search 架构方案");
    assert_eq!(favorite.session_display_name, "Alpha");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn capacity_settings_are_mem_scoped_and_delete_compacts_log() {
    let (root, store) = prepare();
    let library = ChatLibrary::new(&root);
    let initial = library.capacity().unwrap();
    assert_eq!(initial.limit_bytes, Some(FAVORITES_LIMIT_256_MB));
    assert_eq!(initial.used_bytes, 0);
    assert_eq!(
        library
            .update_capacity_limit(Some(FAVORITES_LIMIT_1_GB))
            .unwrap()
            .limit_bytes,
        Some(FAVORITES_LIMIT_1_GB)
    );
    assert_eq!(
        ChatLibrary::new(&root).capacity().unwrap().limit_bytes,
        Some(FAVORITES_LIMIT_1_GB)
    );
    assert!(library.update_capacity_limit(Some(123)).is_err());
    let CreateFavoriteOutcome::Created { favorite, .. } = library
        .create_favorite(&store, "session_a", "turn_a")
        .unwrap()
    else {
        panic!("favorite should be created")
    };
    assert!(library.capacity().unwrap().used_bytes > 0);
    library.delete_favorite(&favorite.id).unwrap();
    assert_eq!(library.capacity().unwrap().used_bytes, 0);
    assert!(library.list_favorites().unwrap().is_empty());
    assert_eq!(
        library.update_capacity_limit(None).unwrap().limit_bytes,
        None
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn fixed_settings_favorites_align_without_touching_content_or_downgrading() {
    let root = temp_dir("schema");
    let library = ChatLibrary::new(&root);
    let path = library.settings_path();
    assert!(library.align_settings().unwrap());
    assert!(!library.align_settings().unwrap());
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        data["_meta"]["defaults"]["max_bytes"],
        FAVORITES_LIMIT_256_MB
    );
    library
        .update_capacity_limit(Some(FAVORITES_LIMIT_256_MB))
        .unwrap();
    data = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(data["_meta"]["defaults"].get("max_bytes").is_none());
    fs::write(&path, br#"{"max_bytes":null,"obsolete":false}"#).unwrap();
    fs::write(library.favorites_path(), b"untouched").unwrap();
    assert!(library.align_settings().unwrap());
    assert_eq!(library.capacity().unwrap().limit_bytes, None);
    data["_meta"]["schema_version"] = 999.into();
    let future = serde_json::to_vec(&data).unwrap();
    fs::write(&path, &future).unwrap();
    assert!(library.align_settings().is_err());
    assert!(library
        .update_capacity_limit(Some(FAVORITES_LIMIT_256_MB))
        .is_err());
    assert_eq!(fs::read(path).unwrap(), future);
    assert_eq!(fs::read(library.favorites_path()).unwrap(), b"untouched");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn fixed_settings_schema_upgrade_is_driven_by_typed_defaults() {
    use agent_core::fixed_settings::{FixedSchema, FixedSettings};
    #[derive(serde::Serialize, serde::Deserialize)]
    struct First {
        removed: bool,
        count: u32,
        pinned: u32,
    }
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Second {
        added: Option<u32>,
        count: u32,
        pinned: u32,
    }
    impl FixedSchema for First {
        const VERSION: u32 = 1;
        fn validate(&self) -> Result<(), String> {
            Ok(())
        }
    }
    impl FixedSchema for Second {
        const VERSION: u32 = 2;
        fn validate(&self) -> Result<(), String> {
            Ok(())
        }
    }
    let root = temp_dir("versions");
    let path = root.join("settings.json");
    let first = || {
        FixedSettings::load(
            path.clone(),
            First {
                removed: true,
                count: 0,
                pinned: 0,
            },
        )
    };
    let second = || {
        FixedSettings::load(
            path.clone(),
            Second {
                added: None,
                count: 2,
                pinned: 2,
            },
        )
    };
    let mut old = first().unwrap();
    old.mark_explicit("pinned");
    old.commit().unwrap();
    let mut upgraded = second().unwrap();
    assert_eq!((upgraded.count, upgraded.pinned), (2, 0));
    assert!(upgraded.commit().unwrap());
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(json.get("removed").is_none());
    assert_eq!(json.get("added"), Some(&serde_json::Value::Null));
    assert!(matches!(first(),Err(e) if e=="settings_newer_schema"));
    assert!(old.commit().is_err());
    assert!(!second().unwrap().commit().unwrap());
    fs::remove_dir_all(root).unwrap();
}
