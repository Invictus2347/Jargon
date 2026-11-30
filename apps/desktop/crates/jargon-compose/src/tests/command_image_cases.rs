//! Command with a screenshot: the window text (a text reply task) and the image travel together,
//! and an image-only Command carries the spoken stance. Neither may combine two reply tasks.
use super::*;

const WINDOW: &str = "Window: Draft\nQuarterly plan\nRevenue grew 12 percent.";
fn text_request(spoken: &str) -> ComposeRequestV1 {
    let mut r = input();
    r.identity.schema_version = 2;
    r.request.intent = Intent::FluentWriting;
    r.request.text = spoken.into();
    r.controls.context_scope = ContextScope::ActiveWindow;
    r.evidence = vec![Evidence {
        id: "window".into(),
        method: "window_ax".into(),
        source_identity: "window:window".into(),
        consent_revision: 1,
        age_ms: 0,
        bounds: "visible".into(),
        truncated: false,
        text: WINDOW.into(),
    }];
    r.request.reply_task = Some(ReplyTaskData {
        source_context_id: "window".into(),
        source_kind: ReplySourceKind::Unknown,
        chosen_start: 0,
        chosen_end: WINDOW.len() as u32,
        selection: ReplyMessageSelection::UserSelectedSpan,
        user_response_instruction: spoken.into(),
        stance: ReplyStance::Custom,
        stance_provenance: ReplyStanceProvenance::ExplicitUserChoice,
        custom_stance: Some(SPOKEN_STANCE.into()),
        grounding: None,
        destination: None,
    });
    r
}
fn evidence() -> ImageEvidenceV2 {
    ImageEvidenceV2 {
        image_id: uuid::Uuid::new_v4().to_string(),
        mime: "image/png".into(),
        width: 1200,
        height: 800,
        byte_count: 4096,
        preprocessing_revision: "bounded-png-v1".into(),
        capability_profile_id: "native-vision".into(),
        capability_profile_revision: 1,
        consent_revision: 1,
    }
}
fn prepared(request: ComposeRequestV2) -> Compiled {
    let Compilation::Prepared(c) = compile_v2(
        request.clone(),
        &request.text.identity,
        &request.text.policy,
        &TestBudget,
    )
    .unwrap() else {
        panic!("must compile")
    };
    *c
}
#[test]
fn window_text_and_screenshot_travel_together_with_the_command_guidance() {
    let text = text_request("summarize this");
    let image = evidence();
    let request = ComposeRequestV2 {
        text,
        image_evidence: Some(image.clone()),
        capability_profile_revision: 1,
        image_reply: None,
    };
    let compiled = prepared(request);
    let data: serde_json::Value = serde_json::from_str(compiled.payload()).unwrap();
    assert_eq!(data["reply_task"]["source_context_id"], "window");
    assert_eq!(data["image_evidence"]["image_id"], image.image_id);
    assert_eq!(data["evidence"][0]["text"], WINDOW);
    assert!(compiled.policy().ends_with(COMMAND_IMAGE_POLICY));
}
#[test]
fn text_reply_and_image_reply_never_combine() {
    let text = text_request("summarize this");
    let image = evidence();
    let both = ComposeRequestV2 {
        text,
        capability_profile_revision: 1,
        image_reply: Some(ImageReplyTask {
            image_id: image.image_id.clone(),
            user_response_instruction: "summarize this".into(),
            stance: ReplyStance::Custom,
            custom_stance: Some(SPOKEN_STANCE.into()),
            grounding: None,
            destination: None,
        }),
        image_evidence: Some(image),
    };
    assert!(compile_v2(
        both.clone(),
        &both.text.identity,
        &both.text.policy,
        &TestBudget
    )
    .is_err());
}
#[test]
fn an_image_only_command_carries_the_spoken_stance_and_the_command_guidance() {
    let mut text = input();
    text.identity.schema_version = 2;
    text.request.intent = Intent::FluentWriting;
    text.request.text = "what is on this slide".into();
    let image = evidence();
    let request = ComposeRequestV2 {
        text,
        capability_profile_revision: 1,
        image_reply: Some(ImageReplyTask {
            image_id: image.image_id.clone(),
            user_response_instruction: "what is on this slide".into(),
            stance: ReplyStance::Custom,
            custom_stance: Some(SPOKEN_STANCE.into()),
            grounding: None,
            destination: None,
        }),
        image_evidence: Some(image),
    };
    let compiled = prepared(request);
    assert!(compiled.payload().contains("image_reply"));
    assert!(compiled.policy().ends_with(COMMAND_IMAGE_POLICY));
}
#[test]
fn requests_without_a_spoken_command_do_not_pay_for_the_command_guidance() {
    let mut text = input();
    text.identity.schema_version = 2;
    text.request.intent = Intent::FluentWriting;
    let image = evidence();
    let request = ComposeRequestV2 {
        text,
        capability_profile_revision: 1,
        image_reply: Some(ImageReplyTask {
            image_id: image.image_id.clone(),
            user_response_instruction: "reply".into(),
            stance: ReplyStance::Decline,
            custom_stance: None,
            grounding: None,
            destination: None,
        }),
        image_evidence: Some(image),
    };
    let mut request = request;
    request
        .image_reply
        .as_mut()
        .unwrap()
        .user_response_instruction = request.text.request.text.clone();
    assert!(!prepared(request).policy().contains(COMMAND_IMAGE_POLICY));
    let plain = prepared(ComposeRequestV2 {
        text: text_request("x"),
        image_evidence: None,
        capability_profile_revision: 1,
        image_reply: None,
    });
    assert!(!plain.policy().contains(COMMAND_IMAGE_POLICY));
}
