use super::*;

#[test]
fn foreground_skill_cli_requires_both_server_and_image() {
    let server = Server::open(Scope {
        diagram: None,
        settings: None,
    })
    .unwrap();
    let image = env::current_exe().unwrap();
    for (scope, path) in [(None, Some(image.clone())), (Some(&server), None)] {
        let mut command = Command::new("unused");
        command.env(CHANNEL, "9:outer").env(EXE, "outer");
        configure_with(&mut command, scope, path);
        for key in [EXE, CHANNEL] {
            assert!(command
                .get_envs()
                .any(|(name, value)| name == key && value.is_none()));
        }
    }
    let mut command = Command::new("unused");
    configure_with(&mut command, Some(&server), Some(image.clone()));
    let value = |key: &str| {
        command
            .get_envs()
            .find(|(name, _)| *name == key)
            .and_then(|(_, value)| value)
    };
    assert_eq!(value(EXE), Some(image.as_os_str()));
    let expected = format!("{}:{}", server.port, server.secret);
    assert!(value(CHANNEL).is_some_and(|v| v == expected.as_str()));
}
