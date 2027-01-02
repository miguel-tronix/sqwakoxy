use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, FontFamily, FontId};
use sqwakvox_acp::doc as acp_doc;
use sqwakvox_acp::{
    AcpEvent, ConfigOptionChoiceView, ConfigOptionKindView, ConfigOptionView, ContextScope,
    DocRequest, RectView, ToolCallView, UiUpdate,
};
use sqwakvox_doc::{DocId, DocInfo};

use super::chat_pane::chat_image_texture;
use super::{
    AgentDocEntry, BAR_BLUE, BAR_GREEN, BAR_RED, BAR_TRACK, ChartPalette, ChatImage, ChatItem,
    ImageSaveError, OpenDocument, PresenterApp, ResponseBlock, ResponseGroup, ResponseZoom,
    SYSTEM_SANS_CANDIDATES, SyncKind, ThemeMode, build_chat_layout_job_with_fonts,
    build_chat_layout_job_with_palette, default_agent_command_from_env, default_image_filename,
    derive_response_title, effective_render_dpi, ensure_proportional_hack_fallback,
    format_open_command, image_display_size, install_system_sans_font, page_display_size,
    parse_active_docs_range, parse_agent_docs_list, redact_key_command, save_image_to_path,
};

pub(super) fn temp_doc(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sqwakvox-gui-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, body).unwrap();
    path
}

pub(super) fn drain_doc_events_until(
    app: &mut PresenterApp,
    predicate: impl Fn(&PresenterApp) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate(app) && Instant::now() < deadline {
        if let Ok(event) = app.doc_events.recv_timeout(Duration::from_millis(50)) {
            app.handle_doc_event(event, None);
        }
    }
    while let Ok(event) = app.doc_events.try_recv() {
        app.handle_doc_event(event, None);
    }
    assert!(predicate(app), "timed out waiting for document events");
}

#[test]
fn default_agent_command_prefers_env_override() {
    assert_eq!(
        default_agent_command_from_env(Some("  claude-code-acp --stdio  ")),
        "claude-code-acp --stdio"
    );
}

#[test]
fn default_agent_command_ignores_empty_env_override() {
    let fallback = default_agent_command_from_env(Some("   "));
    assert!(!fallback.is_empty());
}

#[test]
fn format_open_command_quotes_paths_with_spaces() {
    assert_eq!(
        format_open_command(Path::new("/tmp/doc.pdf")),
        "/open /tmp/doc.pdf"
    );
    assert_eq!(
        format_open_command(Path::new("/tmp/my doc.pdf")),
        "/open \"/tmp/my doc.pdf\""
    );
}

#[test]
fn parse_active_docs_range_extracts_active_window() {
    let sample = "Activated already-loaded document `fs023-sample-financial-statements.pdf`.### Open Documents\n\n1. **(active)** `fs023-sample-financial-statements.pdf` — domain: `[Presenter`, 7 table(s), 9604 chars, pages 1-7/7\n   `/home2/app2/sqwakvox/samples/fs023-sample-financial-statements.pdf`";
    assert_eq!(parse_active_docs_range(sample), Some((1, 7)));
    assert_eq!(
        parse_active_docs_range("1. **(active)** `a.pdf` — pages 5/10"),
        Some((5, 5))
    );
    assert_eq!(parse_active_docs_range("No active docs"), None);
}

#[test]
fn redact_key_command_hides_secrets_but_preserves_status_and_clear() {
    assert_eq!(redact_key_command("/key"), "/key");
    assert_eq!(redact_key_command("/key clear"), "/key clear");
    assert_eq!(
        redact_key_command("/key clear anthropic"),
        "/key clear anthropic"
    );
    assert_eq!(redact_key_command("/key sk-ant-secret"), "/key [redacted]");
    assert_eq!(
        redact_key_command("/key anthropic sk-ant-secret"),
        "/key anthropic [redacted]"
    );
    assert_eq!(redact_key_command("/page 3"), "/page 3");
}

#[test]
fn proportional_font_family_includes_hack_fallback_for_block_glyphs() {
    let mut fonts = egui::FontDefinitions::default();
    ensure_proportional_hack_fallback(&mut fonts);
    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .expect("proportional family");
    assert!(proportional.iter().any(|name| name == "Hack"));
}

#[test]
fn system_sans_font_is_inserted_first_when_found_and_skips_missing_paths() {
    let mut missing_fonts = egui::FontDefinitions::default();
    assert_eq!(
        install_system_sans_font(&mut missing_fonts, &["/nonexistent/font.ttf"]),
        None
    );
    assert!(!missing_fonts.font_data.contains_key("SystemSans"));

    let mut fonts = egui::FontDefinitions::default();
    let loaded = install_system_sans_font(&mut fonts, SYSTEM_SANS_CANDIDATES);
    ensure_proportional_hack_fallback(&mut fonts);
    if loaded.is_some() {
        assert!(fonts.font_data.contains_key("SystemSans"));
        let proportional = fonts
            .families
            .get(&FontFamily::Proportional)
            .expect("proportional family");
        assert_eq!(proportional.first().map(String::as_str), Some("SystemSans"));
        assert!(proportional.iter().any(|name| name == "Hack"));
    }
}

#[test]
fn bar_chart_colors_diverging_unicode_and_hollow_square_bars() {
    let chart = "\
### **2. Bar Chart (% Change of Key Operating Items & Totals)**

```text
Item                   % Change   Chart (Decreases < 0% | Increases > 0%)
-------------------------------------------------------------------------
Cash & cash equivalents  -37.58%  □□□□□□□□□□|
Motor vehicles            -4.08%           □|
Reserves                   0.00%            |
Other current assets      +6.53%            |□□
Employee provisions (Non-Current) +12.00%   |████████
```";
    let default_color = Color32::WHITE;
    let prop_font = FontId::proportional(14.0);
    let mono_font = FontId::monospace(14.0);
    let job = build_chat_layout_job_with_fonts(chart, default_color, prop_font, mono_font.clone());

    let colored_spans: Vec<(&str, Color32, FontFamily)> = job
        .sections
        .iter()
        .filter(|s| s.format.color == BAR_RED || s.format.color == BAR_GREEN)
        .map(|s| {
            (
                &job.text[s.byte_range.start.0..s.byte_range.end.0],
                s.format.color,
                s.format.font_id.family.clone(),
            )
        })
        .collect();

    assert_eq!(
        colored_spans,
        vec![
            ("██████████", BAR_RED, FontFamily::Monospace),
            ("█", BAR_RED, FontFamily::Monospace),
            ("██", BAR_GREEN, FontFamily::Monospace),
            ("████████", BAR_GREEN, FontFamily::Monospace),
        ]
    );
}

#[test]
fn bar_chart_maps_colored_emoji_squares_and_progress_tracks() {
    let sample = "Decrease 🟥🟥🟥| and Increase |🟩🟩🟩 plus progress ████░░░░ 50%";
    let job = build_chat_layout_job_with_fonts(
        sample,
        Color32::WHITE,
        FontId::proportional(14.0),
        FontId::monospace(14.0),
    );

    let spans: Vec<(&str, Color32)> = job
        .sections
        .iter()
        .filter(|s| s.format.color != Color32::WHITE)
        .map(|s| {
            (
                &job.text[s.byte_range.start.0..s.byte_range.end.0],
                s.format.color,
            )
        })
        .collect();

    assert_eq!(
        spans,
        vec![
            ("███", BAR_RED),
            ("███", BAR_GREEN),
            ("████", BAR_BLUE),
            ("░░░░", BAR_TRACK),
        ]
    );
}

#[test]
fn parse_agent_docs_list_extracts_documents_and_keeps_web_page_urls() {
    let sample = "\
Activated already-loaded document `report-b.pdf`.### Open Documents

1. `report-a.pdf` — domain: `financial`, 3 table(s), 4100 chars, pages 1-5/10
`/tmp/dir a/report-a.pdf`
2. **(active)** `report-b.pdf` — domain: `financial`, 7 table(s), 9604 chars, pages 2-7/7
`/tmp/report-b.pdf`
3. `docs-site` — domain: `swe`, 1200 chars, pages 1/3
`https://example.com/docs`";

    let parsed = parse_agent_docs_list(sample).expect("parsed entries");
    assert_eq!(
        parsed,
        vec![
            AgentDocEntry {
                index: 1,
                name: "report-a.pdf".to_string(),
                path: Some(PathBuf::from("/tmp/dir a/report-a.pdf")),
                active: false,
                page_range: Some((1, 5)),
            },
            AgentDocEntry {
                index: 2,
                name: "report-b.pdf".to_string(),
                path: Some(PathBuf::from("/tmp/report-b.pdf")),
                active: true,
                page_range: Some((2, 7)),
            },
            AgentDocEntry {
                index: 3,
                name: "docs-site".to_string(),
                path: Some(PathBuf::from("https://example.com/docs")),
                active: false,
                page_range: Some((1, 1)),
            },
        ]
    );
}

#[test]
fn loading_second_document_keeps_first_open_and_preserves_state() {
    let path_a = temp_doc("multi-a.txt", "page1-a\u{c}page2-a\u{c}page3-a");
    let path_b = temp_doc("multi-b.txt", "page1-b\u{c}page2-b");

    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path_a.clone());
    drain_doc_events_until(&mut app, |a| {
        a.open_docs.len() == 1
            && a.active_doc()
                .and_then(|d| d.rendered_page.as_ref())
                .is_some()
    });
    let doc_a_id = app.active_doc_id.clone().unwrap();
    app.navigate_to_page(&doc_a_id, 2, true);
    drain_doc_events_until(&mut app, |a| {
        a.doc_by_id(&doc_a_id)
            .and_then(|d| d.rendered_page.as_ref())
            .is_some_and(|p| p.page == 2)
    });

    // Loading a second document appends it rather than replacing doc A.
    app.load_document(path_b.clone());
    drain_doc_events_until(&mut app, |a| {
        a.open_docs.len() == 2
            && a.active_doc()
                .and_then(|d| d.rendered_page.as_ref())
                .is_some()
    });
    let doc_b_id = app.active_doc_id.clone().unwrap();
    assert_ne!(doc_a_id, doc_b_id);
    assert_eq!(app.open_docs.len(), 2);
    assert_eq!(app.pending_sync_opens.len(), 2);

    // Reloading doc A focuses existing tab instead of duplicating.
    app.load_document(path_a.clone());
    assert_eq!(app.open_docs.len(), 2);
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));
    assert_eq!(app.active_doc().unwrap().current_page, 2);
    assert_eq!(app.page_input, "2");

    // Closing doc A switches to doc B without losing doc B's rendered page.
    app.close_document(&doc_a_id, true);
    assert_eq!(app.open_docs.len(), 1);
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
    assert_eq!(app.active_doc().unwrap().current_page, 1);

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
}

#[test]
fn agent_docs_reply_syncs_missing_docs_switches_active_and_handles_close() {
    let path_a = temp_doc("sync-a.txt", "alpha1\u{c}alpha2");
    let path_b = temp_doc("sync-b.txt", "beta1\u{c}beta2\u{c}beta3");

    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path_a.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    app.pending_sync_opens.clear();
    let doc_a_id = app.active_doc_id.clone().unwrap();

    // Simulate agent reporting both doc A and doc B (with doc B active) after /open in chat.
    let reply = format!(
        "### Open Documents\n\n\
            1. `sync-a.txt` — pages 1-2/2\n   `{}`\n\
            2. **(active)** `sync-b.txt` — pages 2-3/3\n   `{}`",
        path_a.display(),
        path_b.display()
    );
    app.active_turn_doc_id = Some(doc_a_id.clone());
    app.turn_chat_start = app.turn_chat().len();
    app.turn_chat_mut().push(ChatItem::Agent(reply));
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });

    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
    let doc_b_id = app.find_doc_by_path(&path_b).expect("doc B auto-loaded");
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
    assert_eq!(
        app.doc_by_id(&doc_a_id).unwrap().loaded_page_range,
        Some((1, 2))
    );
    assert_eq!(
        app.doc_by_id(&doc_b_id).unwrap().loaded_page_range,
        Some((2, 3))
    );
    assert_eq!(app.doc_by_id(&doc_b_id).unwrap().current_page, 2);
    // Auto-loaded from agent should NOT echo /open back.
    assert!(app.pending_sync_opens.is_empty());

    // Agent switches back to doc A (e.g. via /switch 1).
    let switch_reply = format!(
        "### Open Documents\n\n\
            1. **(active)** `sync-a.txt` — pages 1-2/2\n   `{}`\n\
            2. `sync-b.txt` — pages 2-3/3\n   `{}`",
        path_a.display(),
        path_b.display()
    );
    app.active_turn_doc_id = Some(doc_b_id.clone());
    app.turn_chat_start = app.turn_chat().len();
    app.turn_chat_mut().push(ChatItem::Agent(switch_reply));
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));

    // Agent closes doc B via /close in chat.
    let close_reply = format!(
        "Closed `sync-b.txt`.\n\n### Open Documents\n\n\
            1. **(active)** `sync-a.txt` — pages 1-2/2\n   `{}`",
        path_a.display()
    );
    app.active_sync_kind = Some(SyncKind::UserClose);
    app.active_turn_doc_id = Some(doc_a_id.clone());
    app.turn_chat_start = app.turn_chat().len();
    app.turn_chat_mut().push(ChatItem::Agent(close_reply));
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });
    assert_eq!(app.open_docs.len(), 1);
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
}

#[test]
fn doc_seek_switches_to_existing_or_loads_new_document_without_replacing_tabs() {
    let path_a = temp_doc("seek-a.txt", "a1\u{c}a2");
    let path_b = temp_doc("seek-b.txt", "b1\u{c}b2\u{c}b3");

    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path_a.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_a_id = app.active_doc_id.clone().unwrap();

    let rect = RectView {
        x: 0.1,
        y: 0.2,
        width: 0.5,
        height: 0.1,
    };
    app.handle_ui_update(UiUpdate::DocSeek {
        doc_id: None,
        path: Some(path_b.clone()),
        page: 3,
        rect: Some(rect.clone()),
    });
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
    let doc_b_id = app.find_doc_by_path(&path_b).unwrap();
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
    assert_eq!(app.doc_by_id(&doc_b_id).unwrap().current_page, 3);
    assert_eq!(app.doc_by_id(&doc_b_id).unwrap().highlight_rect, Some(rect));

    // Seek back to doc A by doc_id.
    app.handle_ui_update(UiUpdate::DocSeek {
        doc_id: Some(doc_a_id.0.clone()),
        path: None,
        page: 2,
        rect: None,
    });
    assert_eq!(app.open_docs.len(), 2);
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));
    assert_eq!(app.doc_by_id(&doc_a_id).unwrap().current_page, 2);

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
}

#[test]
fn tab_label_disambiguates_duplicate_titles() {
    let path_a = temp_doc("dir1/notes.md", "# Overview\n\nFirst.");
    let path_b = temp_doc("dir2/notes.md", "# Overview\n\nSecond.");

    let mut app = PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone()]);
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
    let labels: Vec<String> = app.open_docs.iter().map(|d| app.tab_label(d)).collect();
    assert_eq!(labels, vec!["dir1/notes.md", "dir2/notes.md"]);

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
}

#[test]
fn chats_are_segregated_per_document_and_route_in_flight_turns_correctly() {
    let path_a = temp_doc("chat-a.txt", "doc A");
    let path_b = temp_doc("chat-b.txt", "doc B");

    let mut app = PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone()]);
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
    let doc_a_id = app.find_doc_by_path(&path_a).unwrap();
    let doc_b_id = app.find_doc_by_path(&path_b).unwrap();

    // Start a turn on doc A.
    app.activate_document(&doc_a_id, false);
    app.active_turn_doc_id = Some(doc_a_id.clone());
    app.turn_active = true;
    app.chat_for_doc_mut(Some(&doc_a_id))
        .push(ChatItem::User("Question about A".to_string()));
    app.turn_chat_start = app.turn_chat().len();

    // User switches to doc B mid-turn.
    app.activate_document(&doc_b_id, false);
    assert!(app.active_chat().is_empty());

    // Streamed response for doc A must still land in doc A's chat, not doc B's.
    app.handle_ui_update(UiUpdate::AgentMessage("Answer for A".to_string()));
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });

    assert!(!app.turn_active);
    assert!(app.active_turn_doc_id.is_none());
    assert!(app.doc_by_id(&doc_b_id).unwrap().chat.is_empty());
    assert_eq!(app.doc_by_id(&doc_a_id).unwrap().chat.len(), 2);

    // Switching back to doc A shows its segregated history.
    app.activate_document(&doc_a_id, false);
    assert_eq!(app.active_chat().len(), 2);

    // New Session clears all document chats.
    app.clear_all_chats();
    assert!(app.doc_by_id(&doc_a_id).unwrap().chat.is_empty());
    assert!(app.doc_by_id(&doc_b_id).unwrap().chat.is_empty());

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
}

#[test]
fn prompt_context_defaults_to_active_doc_and_supports_all_open_docs_in_expert_area() {
    let path_a = temp_doc("swe-a.md", "# A");
    let path_b = temp_doc("swe-b.md", "# B");
    let path_c = temp_doc("swe-c.md", "# C");

    let mut app =
        PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone(), path_c.clone()]);
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 3);
    app.config_options.push(ConfigOptionView {
        id: "domain".to_string(),
        name: "Domain".to_string(),
        description: None,
        category: Some("mode".to_string()),
        kind: ConfigOptionKindView::Select {
            current_value: "swe".to_string(),
            options: vec![ConfigOptionChoiceView {
                id: "swe".to_string(),
                name: "SWE".to_string(),
                description: None,
                group: None,
            }],
        },
    });

    let doc_b_id = app.find_doc_by_path(&path_b).unwrap();
    app.activate_document(&doc_b_id, false);

    // Default is ActiveDocument only.
    assert_eq!(app.context_scope, ContextScope::ActiveDocument);
    let default_ctx = app.build_prompt_context(Some(&doc_b_id), false);
    assert_eq!(default_ctx.scope, ContextScope::ActiveDocument);
    assert!(default_ctx.documents.is_empty());
    assert_eq!(default_ctx.doc_id.as_deref(), Some(doc_b_id.as_str()));

    // Switching to AllOpenDocuments includes all 3 docs and the SWE expert area.
    app.context_scope = ContextScope::AllOpenDocuments;
    let all_ctx = app.build_prompt_context(Some(&doc_b_id), false);
    assert_eq!(all_ctx.scope, ContextScope::AllOpenDocuments);
    assert_eq!(all_ctx.expert_area.as_deref(), Some("SWE"));
    assert_eq!(all_ctx.documents.len(), 3);
    assert!(all_ctx.documents[0].active);
    assert_eq!(all_ctx.documents[0].doc_id, doc_b_id.0);

    // Internal sync prompts still force single-document context.
    let sync_ctx = app.build_prompt_context(Some(&doc_b_id), true);
    assert_eq!(sync_ctx.scope, ContextScope::ActiveDocument);
    assert!(sync_ctx.documents.is_empty());

    let _ = fs::remove_file(path_a);
    let _ = fs::remove_file(path_b);
    let _ = fs::remove_file(path_c);
}

/// A web page loaded by the presenter must reach the agent as context.
pub(super) fn web_doc(url: &str) -> DocInfo {
    DocInfo {
        doc_id: DocId::new("doc-web"),
        path: PathBuf::from("/home/user/.cache/sqwakvox/web/example.com-abcd.html"),
        title: "Example Docs".to_string(),
        page_count: 3,
        mime_type: "text/html".to_string(),
        outline: Vec::new(),
        source_url: Some(url.to_string()),
    }
}

#[test]
fn prompt_context_passes_the_web_page_url_to_the_agent() {
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.open_docs.push(OpenDocument::new(
        web_doc("https://example.com/docs"),
        120,
        1,
    ));
    app.active_doc_id = Some(DocId::new("doc-web"));

    let context = app.build_prompt_context(None, false);
    assert_eq!(context.url.as_deref(), Some("https://example.com/docs"));
    assert_eq!(
        context.doc_path.as_deref(),
        Some(Path::new(
            "/home/user/.cache/sqwakvox/web/example.com-abcd.html"
        ))
    );

    let prefix = context.render_prefix().expect("prefix");
    assert!(prefix.contains("URL: https://example.com/docs"));

    let meta = context.meta().expect("meta");
    assert_eq!(
        meta["_document"]["url"].as_str(),
        Some("https://example.com/docs")
    );
}

#[test]
fn opening_the_same_url_again_reuses_the_page_and_syncs_the_url() {
    let url = "https://example.com/docs";
    let local = temp_doc("sync-local.md", "# Local");
    let mut app = PresenterApp::new_disconnected(vec![local.clone()]);
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let local_id = app.find_doc_by_path(&local).expect("local document");

    // The web page is open but another document is on screen.
    app.open_docs.push(OpenDocument::new(web_doc(url), 120, 2));
    app.active_doc_id = Some(local_id);
    app.page_input = "1".to_string();

    app.load_document(PathBuf::from(url));
    assert_eq!(app.open_docs.len(), 2, "no duplicate tab for the URL");
    assert!(
        app.pending_loads.is_empty(),
        "the page is not fetched a second time"
    );
    assert_eq!(
        app.active_doc_id.as_ref().map(DocId::as_str),
        Some("doc-web")
    );
    assert_eq!(app.page_input, "2", "the web page's own page state is used");
    assert_eq!(app.url_input, url, "address bar follows the page");

    // The agent is told about the URL rather than the cached copy.
    assert_eq!(app.pending_sync_activate.as_deref(), Some(Path::new(url)));

    let _ = fs::remove_file(local);
}

#[test]
fn address_bar_rejects_non_web_input_without_touching_the_document_worker() {
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_url("ftp://example.com/file");
    assert!(app.open_docs.is_empty());
    assert!(app.pending_loads.is_empty());
    assert!(app.doc_status.contains("URL error"));

    app.load_url("   ");
    assert!(app.open_docs.is_empty());
    assert!(app.pending_loads.is_empty());
}

#[test]
fn themes_provide_light_and_dark_visuals_and_high_contrast_chart_palette() {
    assert!(ThemeMode::Dark.is_dark());
    assert!(ThemeMode::HighContrast.is_dark());
    assert!(!ThemeMode::Light.is_dark());
    assert!(!ThemeMode::Paper.is_dark());

    assert!(!ThemeMode::Light.visuals().dark_mode);
    assert!(!ThemeMode::Paper.visuals().dark_mode);
    assert!(ThemeMode::Dark.visuals().dark_mode);
    assert!(ThemeMode::HighContrast.visuals().dark_mode);
    for mode in ThemeMode::ALL {
        let visuals = mode.visuals();
        assert!(visuals.text_options.font_hinting);
        assert!(!visuals.text_options.subpixel_binning);
    }

    let light_job = build_chat_layout_job_with_palette(
        "Decrease -10% ██|",
        Color32::BLACK,
        FontId::proportional(14.0),
        FontId::monospace(14.0),
        ChartPalette::LIGHT,
    );
    assert!(
        light_job
            .sections
            .iter()
            .any(|s| s.format.color == ChartPalette::LIGHT.red)
    );
}

#[test]
fn render_dpi_follows_zoom_so_pages_are_not_upscaled() {
    // At 1.0 zoom the render DPI is unchanged, so behaviour matches the
    // pre pixel-density-aware rendering exactly.
    assert_eq!(effective_render_dpi(120, 1.0), 120);

    // The app zooms by 1.25, so a 120 dpi page has to be rendered at
    // 150 dpi to put one texture pixel on every screen pixel.
    assert_eq!(effective_render_dpi(120, 1.25), 150);
    assert_eq!(effective_render_dpi(240, 1.25), 300);
}

#[test]
fn render_dpi_agrees_with_the_document_engine_clamp() {
    // DocService::view_page clamps to 36..=300. The caller has to apply the
    // same clamp, otherwise the display size is derived from a DPI that was
    // never used and the page would be drawn at the wrong size.
    assert_eq!(effective_render_dpi(240, 2.0), 300);
    assert_eq!(effective_render_dpi(60, 0.25), 36);
}

#[test]
fn page_display_size_keeps_layout_points_and_fills_screen_pixels() {
    // 1000 texture pixels rendered at 150 dpi are 800 points wide, which
    // becomes 1000 screen pixels again once the 1.25 zoom is applied.
    let size = page_display_size(egui::vec2(1000.0, 1400.0), 120, 1.25);
    assert!((size.x - 800.0).abs() < 0.01, "got {size:?}");
    assert!((size.x * 1.25 - 1000.0).abs() < 0.01, "got {size:?}");

    // At 1.0 zoom nothing changes: the texture is drawn at its own size.
    let size = page_display_size(egui::vec2(1000.0, 1400.0), 120, 1.0);
    assert_eq!(size, egui::vec2(1000.0, 1400.0));
}

#[test]
fn overlapping_turns_preserve_active_turn_until_all_in_flight_turns_finish() {
    let path_a = temp_doc("overlap-a.txt", "page1\u{c}page2");
    let mut app = PresenterApp::new_disconnected(vec![path_a.clone()]);
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_a_id = app.active_doc_id.clone().unwrap();

    app.active_sync_kind = Some(SyncKind::Open);
    app.active_turn_doc_id = Some(doc_a_id.clone());
    app.turn_chat_start = app.turn_chat().len();
    app.handle_acp_event(AcpEvent::PromptStarted {
        session_id: "s1".to_string(),
    });
    // Simulate a second concurrent PromptStarted arriving before the first finishes.
    app.handle_acp_event(AcpEvent::PromptStarted {
        session_id: "s1".to_string(),
    });
    assert!(app.turn_active);
    assert_eq!(app.in_flight_turns, 2);

    // First PromptFinished must not prematurely clear turn_active or active_sync_kind.
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });
    assert!(app.turn_active);
    assert_eq!(app.in_flight_turns, 1);
    assert_eq!(app.active_sync_kind, Some(SyncKind::Open));
    assert_eq!(app.active_turn_doc_id.as_ref(), Some(&doc_a_id));

    // Final PromptFinished completes the /open sync and clears turn state.
    app.turn_chat_mut().push(ChatItem::Agent(
        "Loaded **(active)** `overlap-a.txt` — pages 1-2/2.".to_string(),
    ));
    app.handle_acp_event(AcpEvent::PromptFinished {
        session_id: "s1".to_string(),
        stop_reason: "end_turn".to_string(),
    });
    assert!(!app.turn_active);
    assert_eq!(app.in_flight_turns, 0);
    assert!(app.active_sync_kind.is_none());
    assert!(app.active_turn_doc_id.is_none());
    assert_eq!(
        app.doc_by_id(&doc_a_id).unwrap().loaded_page_range,
        Some((1, 2))
    );

    let _ = fs::remove_file(path_a);
}

// -----------------------------------------------------------------------
// `_doc/*` requests from the agent
// -----------------------------------------------------------------------

#[test]
fn agent_seek_request_jumps_the_canvas_and_replies() {
    let path = temp_doc("agent-seek.txt", "one\u{c}two\u{c}three");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_id = app.active_doc_id.clone().unwrap();

    app.handle_doc_request(
        41,
        DocRequest::Seek(acp_doc::SeekParams {
            session_id: None,
            doc_id: doc_id.0.clone(),
            page: 3,
            rect: None,
            anchor: None,
        }),
    );

    let (request_id, result) = app.doc_replies.last().expect("seek reply").clone();
    assert_eq!(request_id, 41);
    let result = result.expect("seek succeeds");
    assert_eq!(result["currentPage"], 3);
    assert_eq!(app.doc_by_id(&doc_id).unwrap().current_page, 3);
    drain_doc_events_until(&mut app, |a| {
        a.doc_by_id(&doc_id)
            .and_then(|doc| doc.rendered_page.as_ref())
            .is_some_and(|render| render.page == 3)
    });
    let _ = fs::remove_file(path);
}

#[test]
fn agent_image_update_adds_renderable_image_chat_item() {
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.handle_ui_update(UiUpdate::AgentImage {
        data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            .to_string(),
        mime_type: "image/png".to_string(),
        uri: Some("https://example.com/chart.png".to_string()),
    });

    match app.active_chat().last().expect("image chat item") {
        ChatItem::Image(image) => {
            assert_eq!(image.uri.as_deref(), Some("https://example.com/chart.png"));
            assert_eq!(image.mime_type, "image/png");
            let ctx = egui::Context::default();
            assert!(chat_image_texture(&ctx, image).is_some());
        }
        other => panic!("expected image chat item, got {other:?}"),
    }
}

#[test]
fn chat_markdown_renders_headings_rules_bold_italics_and_inline_code() {
    let job = build_chat_layout_job_with_palette(
        "### Summary\nUse `quarkus-smallrye` for **MicroProfile** (*Section 7.8*).\n---",
        Color32::from_rgb(228, 228, 231),
        FontId::proportional(14.0),
        FontId::monospace(14.0),
        ChartPalette::DARK,
    );
    assert!(!job.text.contains("###"));
    assert!(!job.text.contains("**"));
    assert!(!job.text.contains("`"));
    assert!(job.text.contains("Summary"));
    assert!(job.text.contains("────────"));
    assert!(job.sections.iter().any(|s| s.format.italics));
    assert!(
        job.sections
            .iter()
            .any(|s| s.format.font_id == FontId::monospace(14.0))
    );
    assert!(
        job.sections
            .iter()
            .any(|s| s.format.color == Color32::WHITE)
    );
}

#[test]
fn chat_markdown_handles_emojis_and_multibyte_chars_with_inline_delimiters() {
    let job = build_chat_layout_job_with_palette(
        "😀 **Bold** and 🚀 `code` and ✅ *italic* and café *unmatched",
        Color32::from_rgb(228, 228, 231),
        FontId::proportional(14.0),
        FontId::monospace(14.0),
        ChartPalette::DARK,
    );
    assert!(job.text.contains("😀 Bold"));
    assert!(job.text.contains("🚀 code"));
    assert!(job.text.contains("✅ italic"));
    assert!(job.text.contains("café *unmatched"));
    assert!(job.sections.iter().any(|s| s.format.italics));
    assert!(
        job.sections
            .iter()
            .any(|s| s.format.font_id == FontId::monospace(14.0))
    );
}

// -----------------------------------------------------------------------
// Agent Response tab pure domain logic, export & lifecycle
// -----------------------------------------------------------------------

const SAMPLE_PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

#[test]
fn response_group_collects_only_agent_and_image_blocks_in_turn() {
    let img = ChatImage::new(
        SAMPLE_PNG_1X1.to_string(),
        "image/png".to_string(),
        Some("https://example.com/q4.png".to_string()),
    );
    let chat = vec![
        ChatItem::User("Earlier question".to_string()),
        ChatItem::Agent("Earlier answer".to_string()),
        ChatItem::User("Compare Q3 and Q4 revenue\nInclude chart.".to_string()),
        ChatItem::Thought("Checking numbers".to_string()),
        ChatItem::Tool(Box::new(ToolCallView {
            tool_call_id: "t1".to_string(),
            title: "plot".to_string(),
            ..Default::default()
        })),
        ChatItem::Agent("## Q4 Revenue\nUp 12%.".to_string()),
        ChatItem::Image(img.clone()),
        ChatItem::Notice {
            severity: "info".to_string(),
            title: "done".to_string(),
            description: None,
        },
        ChatItem::Agent("Takeaway: growth accelerated.".to_string()),
        ChatItem::User("Next question".to_string()),
        ChatItem::Agent("Next answer".to_string()),
    ];

    let doc_id = DocId::new("doc-fin");
    let group = ResponseGroup::build(&chat, 6, Some(doc_id.clone())).expect("response group");
    assert_eq!(group.source_key.doc_id.as_ref(), Some(&doc_id));
    assert_eq!(group.source_key.turn_anchor_idx, 5);
    assert_eq!(group.source_key.single_image_id, None);
    assert_eq!(
        group.prompt_preview.as_deref(),
        Some("Compare Q3 and Q4 revenue")
    );
    assert_eq!(group.blocks.len(), 3);
    assert!(matches!(&group.blocks[0], ResponseBlock::Text(t) if t.contains("Q4 Revenue")));
    assert!(matches!(&group.blocks[1], ResponseBlock::Image(i) if i.id == img.id));
    assert!(matches!(&group.blocks[2], ResponseBlock::Text(t) if t.contains("Takeaway")));

    // Out-of-bounds and non-agent turns return None.
    assert!(ResponseGroup::build(&chat, 99, None).is_none());
    let empty_turn = vec![ChatItem::User("hello".to_string())];
    assert!(ResponseGroup::build(&empty_turn, 0, None).is_none());

    // Single-image group isolates just that image.
    let single =
        ResponseGroup::build_single_image(&chat, 6, Some(doc_id)).expect("single image group");
    assert_eq!(single.source_key.single_image_id, Some(img.id));
    assert_eq!(single.blocks.len(), 1);
    assert!(matches!(&single.blocks[0], ResponseBlock::Image(i) if i.id == img.id));
    assert!(ResponseGroup::build_single_image(&chat, 5, None).is_none());
}

#[test]
fn response_title_prefers_heading_then_prose_then_uri_then_fallback() {
    let heading_blocks = vec![ResponseBlock::Text(
        "## **Quarterly** Outlook\nDetails".to_string(),
    )];
    assert_eq!(
        derive_response_title(&heading_blocks, 1),
        "Quarterly Outlook"
    );

    let prose_blocks = vec![ResponseBlock::Text("See `summary` below.".to_string())];
    assert_eq!(
        derive_response_title(&prose_blocks, 2),
        "See summary below."
    );

    let img_with_uri = vec![ResponseBlock::Image(ChatImage::new(
        SAMPLE_PNG_1X1.to_string(),
        "image/png".to_string(),
        Some("https://example.com/charts/margin.png?v=2".to_string()),
    ))];
    assert_eq!(derive_response_title(&img_with_uri, 3), "margin.png");

    let img_no_uri = vec![ResponseBlock::Image(ChatImage::new(
        SAMPLE_PNG_1X1.to_string(),
        "image/png".to_string(),
        None,
    ))];
    assert_eq!(derive_response_title(&img_no_uri, 4), "Agent Chart #4");

    assert_eq!(derive_response_title(&[], 5), "Agent Response #5");
}

#[test]
fn response_image_display_size_and_save_errors() {
    let natural = egui::vec2(1200.0, 600.0);
    // FitWidth scales down to max_width.
    let fit = image_display_size(natural, 1.0, 600.0, ResponseZoom::FitWidth);
    assert!((fit.x - 600.0).abs() < 0.01);
    assert!((fit.y - 300.0).abs() < 0.01);
    // FitWidth does not upscale past 100%.
    let no_upscale = image_display_size(natural, 1.0, 2000.0, ResponseZoom::FitWidth);
    assert_eq!(no_upscale, natural);
    // ActualSize accounts for HiDPI pixels_per_point.
    let hidpi = image_display_size(natural, 2.0, 500.0, ResponseZoom::ActualSize);
    assert_eq!(hidpi, egui::vec2(600.0, 300.0));
    // Custom zoom clamps to MIN..=MAX.
    let clamped = image_display_size(natural, 1.0, 500.0, ResponseZoom::Custom(10.0));
    assert_eq!(clamped, natural * ResponseZoom::MAX);

    let good = ChatImage::new(
        SAMPLE_PNG_1X1.to_string(),
        "image/png".to_string(),
        Some("https://example.com/my-chart.png".to_string()),
    );
    assert_eq!(default_image_filename(&good, "Fallback"), "my-chart.png");
    let no_uri = ChatImage::new(SAMPLE_PNG_1X1.to_string(), "image/jpeg".to_string(), None);
    assert_eq!(
        default_image_filename(&no_uri, "Q4 Margin Chart!"),
        "Q4-Margin-Chart.jpg"
    );

    let out_path =
        std::env::temp_dir().join(format!("sqwakvox-response-save-{}.png", std::process::id()));
    let written = save_image_to_path(&good, &out_path).expect("valid png writes");
    assert!(written > 0);
    assert!(out_path.exists());
    let _ = fs::remove_file(&out_path);

    let bad_b64 = ChatImage::new(
        "%%%not-base64%%%".to_string(),
        "image/png".to_string(),
        None,
    );
    assert!(matches!(
        save_image_to_path(&bad_b64, &out_path),
        Err(ImageSaveError::Decode(_))
    ));

    let missing_dir = std::env::temp_dir()
        .join("sqwakvox-nonexistent-dir-xyz")
        .join("chart.png");
    assert!(matches!(
        save_image_to_path(&good, &missing_dir),
        Err(ImageSaveError::Io(_))
    ));
}

#[test]
fn response_tab_lifecycle_is_isolated_from_docs_and_acp_sync() {
    let path = temp_doc("resp-iso.txt", "hello world");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_id = app.active_doc_id.clone().unwrap();
    app.pending_sync_opens.clear();
    app.pending_sync_activate = None;
    app.pending_sync_page = None;

    app.active_turn_doc_id = Some(doc_id.clone());
    app.turn_chat_start = 0;
    app.doc_by_id_mut(&doc_id)
        .unwrap()
        .chat
        .push(ChatItem::User("Explain".to_string()));
    app.doc_by_id_mut(&doc_id)
        .unwrap()
        .chat
        .push(ChatItem::Agent("# Findings\nInitial".to_string()));
    app.turn_chat_start = 1;

    // Opening twice deduplicates to one tab.
    let tab_1 = app.open_response_tab_from_active_chat(1).expect("open tab");
    let tab_1_again = app
        .open_response_tab_from_active_chat(1)
        .expect("reopen tab");
    assert_eq!(tab_1, tab_1_again);
    assert_eq!(app.response_tabs.len(), 1);
    assert_eq!(app.active_response_tab, Some(tab_1));

    // ACP document state & sync queues are untouched.
    assert_eq!(app.active_doc_id.as_ref(), Some(&doc_id));
    assert!(app.pending_sync_opens.is_empty());
    assert!(app.pending_sync_activate.is_none());
    assert!(app.pending_sync_page.is_none());
    let prompt_ctx = app.build_prompt_context(app.active_doc_id.as_ref(), false);
    assert_eq!(prompt_ctx.doc_id.as_deref(), Some(doc_id.as_str()));

    // Streaming update refreshes the already-open tab live.
    app.handle_ui_update(UiUpdate::AgentMessage(" + streamed".to_string()));
    assert!(matches!(
        &app.response_tabs[0].blocks[0],
        ResponseBlock::Text(t) if t.contains("+ streamed")
    ));

    // Closing source document keeps the response tab open.
    app.close_document(&doc_id, true);
    assert_eq!(app.response_tabs.len(), 1);
    assert_eq!(app.active_response_tab, Some(tab_1));

    // Opening a second tab in global chat and closing it falls back cleanly.
    app.global_chat
        .push(ChatItem::Agent("Global note".to_string()));
    let tab_2 = app.open_response_tab_from_active_chat(0).expect("tab 2");
    assert_eq!(app.active_response_tab, Some(tab_2));
    app.close_response_tab(tab_2);
    assert_eq!(app.active_response_tab, Some(tab_1));

    // clear_all_chats detaches source_key without dropping pinned tabs.
    app.clear_all_chats();
    assert_eq!(app.response_tabs.len(), 1);
    assert!(app.response_tabs[0].source_key.is_none());

    app.close_response_tab(tab_1);
    assert!(app.active_response_tab.is_none());
    assert!(app.response_tabs.is_empty());

    let _ = fs::remove_file(path);
}
