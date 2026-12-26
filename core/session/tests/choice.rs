use timem_session::choice::{
    ChoiceAnswer, ChoicePlacement, ChoiceProjection, ChoiceSelection, ChoiceState, Choices,
};

fn card(id: &str, session: &str, deadline_ms: Option<u64>) -> ChoiceProjection {
    ChoiceProjection {
        id: id.into(),
        session_id: session.into(),
        turn_id: "original".into(),
        question: "怎么处理？".into(),
        options: vec!["继续".into(), "停止".into()],
        placement: ChoicePlacement::Working,
        deadline_ms,
        state: ChoiceState::Pending,
        answer: None,
    }
}

fn option(index: usize) -> ChoiceSelection {
    ChoiceSelection {
        option_index: Some(index),
        custom_text: None,
    }
}

#[test]
fn choice_deadline_is_exclusive_and_delivers_timeout_once() {
    let mut choices = Choices::default();
    // The projection still carries `placement` for published clients; the
    // Session stores and returns whatever it was given and never rewrites it.
    let mut final_card = card("pick", "a", Some(500));
    final_card.placement = ChoicePlacement::Final;
    choices.post(final_card).unwrap();
    assert!(choices.expire(499).is_empty());
    assert_eq!(
        choices.confirm("a", "pick", option(0), 500),
        Err("choice_expired")
    );
    let timed_out = choices.expire(500).remove(0);
    assert_eq!(timed_out.state, ChoiceState::TimedOut);
    assert_eq!(timed_out.answer, None, "a timeout is not a user answer");
    assert!(choices.expire(600).is_empty());
    let delivery = choices.take("pick").unwrap();
    assert_eq!(delivery.text, "用户超时没有反馈");
    assert!(delivery.system_input);
    assert_eq!(
        delivery.card.placement,
        ChoicePlacement::Final,
        "passed through"
    );
    assert!(choices.take("pick").is_none());
    choices.settled(delivery, false);
    assert_eq!(
        choices.confirm("a", "pick", option(0), 601),
        Err("choice_already_resolved")
    );
}

#[test]
fn choice_validates_agent_scope_and_never_expires_without_deadline() {
    let mut choices = Choices::default();
    choices.post(card("pick", "a", None)).unwrap();
    assert!(choices.expire(u64::MAX).is_empty());
    assert_eq!(
        choices.confirm("b", "pick", option(0), u64::MAX),
        Err("choice_not_found")
    );
    assert_eq!(
        choices.confirm("a", "pick", option(2), u64::MAX),
        Err("choice_invalid_option")
    );
    let custom = ChoiceSelection {
        option_index: None,
        custom_text: Some(" 自己的答复 ".into()),
    };
    let answered = choices.confirm("a", "pick", custom, u64::MAX).unwrap();
    assert_eq!(answered.state, ChoiceState::Answered);
    // The published card carries the pick itself, so clients can render the
    // outcome instead of parsing the model-visible text or showing a bare state.
    assert_eq!(
        answered.answer,
        Some(ChoiceAnswer {
            option_index: None,
            custom_text: Some("自己的答复".into()),
        })
    );
    assert_eq!(
        choices.snapshot()[0].answer,
        answered.answer,
        "the snapshot must agree with the published card"
    );
    let delivery = choices.take("pick").unwrap();
    assert_eq!(
        delivery.text,
        "怎么处理？\n用户选择了「我想说其他的」：自己的答复"
    );
    assert!(!delivery.system_input);
    assert_eq!(delivery.card.placement, ChoicePlacement::Working);
}

#[test]
fn choice_cancellation_and_capacity_keep_other_agents_independent() {
    let mut choices = Choices::default();
    for i in 0..8 {
        choices.post(card(&format!("a{i}"), "a", None)).unwrap();
    }
    assert_eq!(
        choices.post(card("overflow", "a", None)),
        Err("choice_session_capacity")
    );
    choices.post(card("b0", "b", None)).unwrap();
    choices.confirm("a", "a0", option(1), 0).unwrap();
    assert_eq!(choices.cancel_turn("a", "original").len(), 8);
    assert!(choices.take("a0").is_none());
    assert_eq!(
        choices.confirm("b", "b0", option(1), 0).unwrap().state,
        ChoiceState::Answered
    );
    assert_eq!(
        choices.take("b0").unwrap().text,
        "怎么处理？\n用户选择了第 2 项：停止"
    );
}

#[test]
fn choice_global_capacity_protects_pending_claimed_and_retrying_answers() {
    let mut choices = Choices::default();
    for n in 0..128 {
        choices
            .post(card(&format!("p{n}"), &format!("s{n}"), None))
            .unwrap();
    }
    choices.confirm("s0", "p0", option(1), 0).unwrap();
    let claimed = choices.take("p0").unwrap();
    assert_eq!(
        choices.post(card("new", "extra", None)),
        Err("choice_capacity")
    );
    choices.settled(claimed, true);
    assert_eq!(
        choices.post(card("new", "extra", None)),
        Err("choice_capacity")
    );
    let retry = choices.take("p0").unwrap();
    choices.settled(retry, false);
    for n in 0..512 {
        let id = format!("new{n}");
        choices.post(card(&id, "extra", None)).unwrap();
        choices.confirm("extra", &id, option(0), 0).unwrap();
        let delivery = choices.take(&id).unwrap();
        choices.settled(delivery, false);
    }
    assert_eq!(choices.snapshot().len(), 128);
    assert!(choices.confirm("s1", "p1", option(0), 0).is_ok());
    choices.remove_session("s1");
    assert!(choices.take("p1").is_none());
    assert_eq!(choices.snapshot().len(), 127);
}

#[test]
fn choice_cancel_during_admission_never_requeues_a_rejected_pick() {
    let mut choices = Choices::default();
    choices.post(card("pick", "a", None)).unwrap();
    choices.confirm("a", "pick", option(1), 0).unwrap();
    let claimed = choices.take("pick").unwrap();
    choices.cancel_turn("a", "original");
    choices.settled(claimed, true);
    assert!(choices.take("pick").is_none());
    let card = &choices.snapshot()[0];
    assert_eq!(card.state, ChoiceState::Cancelled);
    assert_eq!(card.answer.as_ref().unwrap().option_index, Some(1));
}
