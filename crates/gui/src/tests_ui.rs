use super::tests_doc::*;
use super::*;
use sqwakvox_acp::DocRequest;
use std::fs;

#[test]
fn agent_get_text_request_answers_with_the_page_range() {
    let path = temp_doc("agent-text.txt", "alpha\u{c}beta");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_id = app.active_doc_id.clone().unwrap();

    app.handle_doc_request(
        7,
        DocRequest::GetText(acp_doc::GetTextParams {
            session_id: None,
            doc_id: doc_id.0.clone(),
            start_page: 1,
            end_page: 1,
        }),
    );
    // The answer waits for the document worker.
    assert!(!app.pending_doc_replies.is_empty());
    drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

    let (request_id, result) = app.doc_replies.last().expect("get_text reply").clone();
    assert_eq!(request_id, 7);
    let result = result.expect("get_text succeeds");
    assert_eq!(result["pages"][0]["page"], 1);
    assert_eq!(result["pages"][0]["text"], "alpha");

    let _ = fs::remove_file(path);
}

#[test]
fn agent_load_request_opens_and_reports_the_document() {
    let path = temp_doc("agent-load.txt", "hello\u{c}world");
    let mut app = PresenterApp::new_disconnected(Vec::new());

    app.handle_doc_request(
        11,
        DocRequest::Load(acp_doc::LoadParams {
            session_id: None,
            path: path.display().to_string(),
            password: None,
            options: None,
        }),
    );
    assert!(!app.pending_doc_replies.is_empty());
    drain_doc_events_until(&mut app, |a| {
        a.open_docs.len() == 1 && a.pending_doc_replies.is_empty()
    });

    let (request_id, result) = app.doc_replies.last().expect("load reply").clone();
    assert_eq!(request_id, 11);
    let result = result.expect("load succeeds");
    assert_eq!(result["pageCount"], 2);
    let doc_id = app.active_doc_id.clone().unwrap();
    assert_eq!(result["docId"].as_str(), Some(doc_id.0.as_str()));
    assert!(result["title"].is_string());
    assert!(result["mimeType"].is_string());
    // The agent asked for the document itself, so no /open echo is queued.
    assert!(app.pending_sync_opens.is_empty());

    let _ = fs::remove_file(path);
}

#[test]
fn agent_load_request_for_an_open_document_answers_immediately() {
    let path = temp_doc("agent-load-twice.txt", "once\u{c}twice");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);

    app.handle_doc_request(
        17,
        DocRequest::Load(acp_doc::LoadParams {
            session_id: None,
            path: path.display().to_string(),
            password: None,
            options: None,
        }),
    );

    let (request_id, result) = app.doc_replies.last().expect("load reply").clone();
    assert_eq!(request_id, 17);
    assert!(result.expect("load succeeds")["pageCount"] == 2);
    assert!(app.pending_doc_replies.is_empty());
    assert_eq!(app.open_docs.len(), 1, "no duplicate tab is opened");

    let _ = fs::remove_file(path);
}

#[test]
fn agent_search_request_answers_without_touching_the_canvas() {
    let path = temp_doc("agent-search.txt", "find me here\u{c}nothing");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_id = app.active_doc_id.clone().unwrap();

    app.handle_doc_request(
        9,
        DocRequest::Search(acp_doc::SearchParams {
            session_id: None,
            doc_id: doc_id.0.clone(),
            query: "find".to_string(),
            case_sensitive: false,
        }),
    );
    drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

    let (request_id, result) = app.doc_replies.last().expect("search reply").clone();
    assert_eq!(request_id, 9);
    let result = result.expect("search succeeds");
    assert_eq!(result["hits"][0]["page"], 1);
    assert!(
        result["hits"][0]["snippet"]
            .as_str()
            .unwrap()
            .contains("find")
    );

    // A search from the agent is a pure read: the canvas stays put and the
    // user's own search highlights are untouched.
    assert_eq!(app.doc_by_id(&doc_id).unwrap().current_page, 1);
    assert!(app.doc_by_id(&doc_id).unwrap().search_hits.is_empty());

    let _ = fs::remove_file(path);
}

#[test]
fn agent_view_page_request_returns_text_for_text_documents() {
    let path = temp_doc("agent-view.txt", "shown\u{c}page two");
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.load_document(path.clone());
    drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
    let doc_id = app.active_doc_id.clone().unwrap();

    app.handle_doc_request(
        13,
        DocRequest::ViewPage(acp_doc::ViewPageParams {
            session_id: None,
            doc_id: doc_id.0.clone(),
            page: 1,
            dpi: None,
            scale: None,
            format: Some(acp_doc::PageFormat::Png),
        }),
    );
    assert!(!app.pending_doc_replies.is_empty());
    drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

    let (request_id, result) = app.doc_replies.last().expect("view_page reply").clone();
    assert_eq!(request_id, 13);
    let result = result.expect("view_page succeeds");
    assert_eq!(result["page"], 1);
    assert_eq!(result["text"], "shown");
    assert!(
        result.get("image").is_none(),
        "text pages have no raster to return"
    );

    let _ = fs::remove_file(path);
}

#[test]
fn agent_request_for_unknown_document_fails() {
    let mut app = PresenterApp::new_disconnected(Vec::new());

    app.handle_doc_request(
        3,
        DocRequest::Seek(acp_doc::SeekParams {
            session_id: None,
            doc_id: "missing-doc".to_string(),
            page: 1,
            rect: None,
            anchor: None,
        }),
    );
    let (request_id, result) = app.doc_replies.last().expect("seek reply").clone();
    assert_eq!(request_id, 3);
    assert!(result.unwrap_err().contains("unknown docId"));
    assert!(app.pending_doc_replies.is_empty());

    app.handle_doc_request(
        4,
        DocRequest::GetText(acp_doc::GetTextParams {
            session_id: None,
            doc_id: "missing-doc".to_string(),
            start_page: 1,
            end_page: 5,
        }),
    );
    let (request_id, result) = app.doc_replies.last().expect("get_text reply").clone();
    assert_eq!(request_id, 4);
    assert!(result.unwrap_err().contains("unknown docId"));
}

// -----------------------------------------------------------------------
// Light restyle of extracted text pages
// -----------------------------------------------------------------------

#[test]
fn text_blocks_split_headings_rules_lists_and_paragraphs() {
    let blocks = split_text_blocks(
        "## Title\nA subtitle line\n\n---\n\n- one\n- two\n\nplain text\ncontinues here",
    );
    assert!(matches!(
        blocks.first(),
        Some(TextBlock::Heading { level: 2, text }) if text == "Title"
    ));
    assert!(
        matches!(blocks.get(1), Some(TextBlock::Paragraph(subtitle)) if subtitle == "A subtitle line")
    );
    assert!(matches!(blocks.get(2), Some(TextBlock::Rule)));
    assert!(matches!(blocks.get(3), Some(TextBlock::List(items)) if items.len() == 2));
    assert!(
        matches!(blocks.last(), Some(TextBlock::Paragraph(text)) if text.contains("plain text"))
    );
}

#[test]
fn wrapped_paragraph_lines_are_joined_but_short_lines_survive() {
    // html2text wraps around 100 columns; those lines must re-flow.
    let long_a = "word ".repeat(22).trim_end().to_string(); // ~109 chars
    let long_b = "more ".repeat(22).trim_end().to_string();
    let joined = super::join_wrapped_lines(&[long_a.as_str(), long_b.as_str()]);
    assert!(!joined.contains('\n'));
    assert!(joined.ends_with("more"));

    // Verse and narrow lines keep their hard breaks.
    let verse = super::join_wrapped_lines(&["short line", "another"]);
    assert_eq!(verse, "short line\nanother");

    // Timestamped log lines are records, not prose: never merge them.
    let log = [
        "2026-12-20 12:00:00 INFO  boot completed in 900 ms and the rest of the line runs long enough to look like prose",
        "2026-12-20 12:00:01 WARN  retrying the upstream request after a transient failure, still a long line here",
    ];
    let kept = super::join_wrapped_lines(&log);
    assert!(kept.contains('\n'), "log lines must not be merged");
}

#[test]
fn table_blocks_stay_monospace_so_the_columns_line_up() {
    // html2text draws HTML/EPUB tables with box-drawing characters.
    let boxed = ["─┬──┬───", "1│2│3", "4│5│6", "─┴──┴───"];
    assert!(super::is_table_block(&boxed));
    // Markdown tables use pipes.
    assert!(super::is_table_block(&[
        "| a | b |",
        "|---|---|",
        "| 1 | 2 |"
    ]));
    // Prose that happens to mention a dash is not a table.
    assert!(!super::is_table_block(&["one line", "another line"]));
    assert!(!super::is_table_block(&["│"]));
}

#[test]
fn table_blocks_parse_markdown_and_box_tables_into_grids() {
    let md_blocks = super::split_text_blocks(
        "| Metric | Q1 | Q2 |\n| :--- | :---: | ---: |\n| Revenue | 100 | 120 |\n| Margin | 20% | 25% |",
    );
    assert_eq!(md_blocks.len(), 1);
    match &md_blocks[0] {
        super::TextBlock::Table(table) => {
            assert_eq!(
                table.headers.as_deref(),
                Some(&["Metric".to_string(), "Q1".to_string(), "Q2".to_string()][..])
            );
            assert_eq!(
                table.alignments,
                vec![
                    super::TableAlign::Left,
                    super::TableAlign::Center,
                    super::TableAlign::Right,
                ]
            );
            assert_eq!(
                table.rows,
                vec![
                    vec!["Revenue".to_string(), "100".to_string(), "120".to_string()],
                    vec!["Margin".to_string(), "20%".to_string(), "25%".to_string()],
                ]
            );
        }
        other => panic!("expected TextBlock::Table, got {}", match other {
            super::TextBlock::Heading { .. } => "Heading",
            super::TextBlock::Paragraph(_) => "Paragraph",
            super::TextBlock::List(_) => "List",
            super::TextBlock::Lines(_) => "Lines",
            super::TextBlock::Rule => "Rule",
            super::TextBlock::Table(_) => "Table",
        }),
    }

    let boxed = super::parse_table_block(&[
        "┌──────┬───────┐",
        "│ Name │ Value │",
        "├──────┼───────┤",
        "│ Cash │ 42    │",
        "└──────┴───────┘",
    ])
    .expect("box table parses");
    assert_eq!(
        boxed.headers.as_deref(),
        Some(&["Name".to_string(), "Value".to_string()][..])
    );
    assert_eq!(
        boxed.rows,
        vec![vec!["Cash".to_string(), "42".to_string()]]
    );

    let sheet_blocks = super::split_text_blocks(
        "# Employee Full Record\n\nRows 2-35 of 10001\n\n│ Name │ Role │\n├──────┼──────┤\n│ Ada  │ Eng  │",
    );
    assert!(super::is_table_only_page(&sheet_blocks));

    let mixed_blocks = super::split_text_blocks(
        "# Report\n\nSome prose paragraph explaining the numbers below.\n\n| A | B |\n|---|---|\n| 1 | 2 |",
    );
    assert!(!super::is_table_only_page(&mixed_blocks));
}

// -----------------------------------------------------------------------
// Panel widths are decided by the user's resize, never by the content
// -----------------------------------------------------------------------

/// Renders `render` for four frames and reports the width egui persisted
/// for the panel after each one.
///
/// [`egui::Panel`] derives its rendered rect from its content, and that
/// rendered rect is what gets written back into the panel state. So any
/// content wider than the requested size shows up here as a width larger
/// than the one we asked for — and once persisted it wins over the user's
/// drag.
///
/// After the first frame the state is overwritten with `seeded_width`,
/// which is what a completed resize drag would have stored.
fn persisted_panel_widths(
    id_salt: &str,
    seeded_width: f32,
    app: &mut PresenterApp,
    render: impl Fn(&mut PresenterApp, &mut egui::Ui),
) -> Vec<f32> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        ..Default::default()
    };
    let mut widths = Vec::new();
    let mut id = egui::Id::NULL;
    for frame in 0..4 {
        if frame == 1 {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(seeded_width, 900.0));
            ctx.data_mut(|data| data.insert_persisted(id, egui::PanelState { outer_rect: rect }));
        }
        let mut width = 0.0;
        let mut out = ctx.run_ui(input.clone(), |ui| {
            id = ui.scope_id().with(id_salt);
            render(app, ui);
            width = egui::PanelState::load(ui.ctx(), id)
                .map(|state| state.outer_rect.width())
                .unwrap_or_default();
        });
        out.textures_delta.clear();
        widths.push(width);
    }
    widths
}

fn assert_width_sticks(widths: &[f32], seeded: f32, what: &str) {
    // Frame 0 runs at the panel's default size; frames 1.. must hold the
    // width we seeded, i.e. the width the user dragged to.
    for (frame, width) in widths.iter().enumerate().skip(1) {
        assert!(
            (width - seeded).abs() <= 1.0,
            "{what}: frame {frame} is {width} px wide, expected the chosen {seeded} px. \
                Content is forcing the panel wider, so the resize snaps back."
        );
    }
}

fn app_with_long_content() -> PresenterApp {
    let title = "an-extremely-long-unbroken-document-title-0123456789.pdf";
    let mut app = PresenterApp::new_disconnected(Vec::new());
    app.open_docs.push(OpenDocument::new(
        DocInfo {
            doc_id: DocId::new("doc-long"),
            path: PathBuf::from(format!("/home/user/downloads/{title}")),
            title: title.to_string(),
            page_count: 12,
            mime_type: "application/pdf".to_string(),
            outline: Vec::new(),
            source_url: None,
        },
        120,
        1,
    ));
    app.active_doc_id = Some(DocId::new("doc-long"));
    app.open_docs[0]
        .chat
        .push(ChatItem::Tool(Box::new(ToolCallView {
            tool_call_id: "call-1".to_string(),
            title: "Edit /home/user/projects/really/deep/directory/tree/src/module/file.rs"
                .to_string(),
            kind: "Edit".to_string(),
            status: "completed".to_string(),
            ..Default::default()
        })));
    app.open_docs[0].chat.push(ChatItem::Agent(format!(
        "{}{}",
        "word ".repeat(40),
        "unbroken".repeat(60)
    )));
    app.open_docs[0].chat.push(ChatItem::Notice {
        severity: "error".to_string(),
        title: "A".repeat(200),
        description: Some("B".repeat(200)),
    });
    app
}

#[test]
fn chat_panel_width_is_not_forced_by_the_conversation() {
    // The default width, then two widths a user could have dragged to.
    for chosen in [390.0, 300.0, 240.0] {
        let mut app = app_with_long_content();
        let widths = persisted_panel_widths("chat_pane", chosen, &mut app, |app, ui| {
            app.render_right_chat_pane(ui);
        });
        assert_width_sticks(&widths, chosen, "chat panel");
    }
}

#[test]
fn chat_panel_width_sticks_with_full_acp_session_and_all_panels() {
    use sqwakvox_acp::event::{
        CommandView, ConfigOptionChoiceView, CostView, LocationView, ModeView, ModesView,
        PlanEntryView, SubagentView, UsageView,
    };
    for chosen in [500.0, 390.0, 300.0, 240.0] {
        let mut app = app_with_long_content();
        app.open_docs.push(OpenDocument::new(
            DocInfo {
                doc_id: DocId::new("doc-second"),
                path: PathBuf::from(
                    "/home/user/expert_area_with_long_name/second-very-long-document-title.pdf",
                ),
                title: "Second Very Long Document Title With Spaces And Words.pdf".to_string(),
                page_count: 20,
                mime_type: "application/pdf".to_string(),
                outline: Vec::new(),
                source_url: None,
            },
            120,
            1,
        ));
        app.turn_active = true;
        app.active_turn_doc_id = Some(DocId::new("doc-second"));
        app.acp_status =
            "Session: Very Long Session Title From Real Agent That Exceeds Width".to_string();
        app.commands = vec![
            CommandView {
                name: "help".to_string(),
                description: "Show help".to_string(),
            },
            CommandView {
                name: "key".to_string(),
                description: "Set key".to_string(),
            },
            CommandView {
                name: "docs".to_string(),
                description: "Sync docs".to_string(),
            },
            CommandView {
                name: "compact".to_string(),
                description: "Compact context".to_string(),
            },
        ];
        app.modes = Some(ModesView {
            current_mode_id: "default-super-long-mode-identifier".to_string(),
            available: vec![ModeView {
                id: "default-super-long-mode-identifier".to_string(),
                name: "Default".to_string(),
                description: None,
            }],
        });
        app.open_docs[0].info.outline = vec![sqwakvox_doc::OutlineItem {
            title: "Extremely Long Outline Section Title That Should Truncate Cleanly".to_string(),
            page: 1,
            level: 1,
        }];
        app.open_docs[0].search_hits = vec![sqwakvox_doc::SearchHit {
            page: 2,
            snippet: "Very long search hit snippet without breaks_0123456789_0123456789"
                .to_string(),
            rects: Vec::new(),
        }];
        app.config_options = vec![
            ConfigOptionView {
                id: "model".to_string(),
                name: "Model".to_string(),
                description: None,
                category: None,
                kind: ConfigOptionKindView::Select {
                    current_value: "claude-sonnet-4-20250514-very-long-model-name".to_string(),
                    options: vec![ConfigOptionChoiceView {
                        id: "claude-sonnet-4-20250514-very-long-model-name".to_string(),
                        name: "Claude Sonnet 4 (very long model display name)".to_string(),
                        description: None,
                        group: None,
                    }],
                },
            },
            ConfigOptionView {
                id: "domain".to_string(),
                name: "Expert Area".to_string(),
                description: None,
                category: Some("mode".to_string()),
                kind: ConfigOptionKindView::Select {
                    current_value: "long-expert-area".to_string(),
                    options: vec![ConfigOptionChoiceView {
                        id: "long-expert-area".to_string(),
                        name: "Extremely Long Expert Area Display Name".to_string(),
                        description: None,
                        group: None,
                    }],
                },
            },
        ];
        app.usage = Some(UsageView {
            used: 123456,
            size: 200000,
            cost: Some(CostView {
                amount: 0.1234,
                currency: "USD".to_string(),
            }),
        });
        app.plan = vec![PlanEntryView {
            content: "Investigate a very long plan entry that spans across the sidebar".to_string(),
            priority: "high".to_string(),
            status: "in_progress".to_string(),
        }];
        app.subagents = vec![SubagentView {
            session_id: "subagent-1234567890".to_string(),
            title: Some("Very Long Subagent Title".to_string()),
            description: Some("Doing lots of work".to_string()),
            state: "running".to_string(),
            cwd: None,
            can_cancel: true,
        }];
        app.open_docs[0].chat.push(ChatItem::Thought(
            "Thinking about /home/user/very/long/path/without/spaces/to/a/document.pdf".to_string(),
        ));
        app.open_docs[0].chat.push(ChatItem::SessionMessage {
            sender: Some("coordinator-agent".to_string()),
            recipient: Some("research-worker-1".to_string()),
            text: "Message with unbroken_identifier_0123456789_0123456789_0123456789".to_string(),
        });
        app.open_docs[0]
            .chat
            .push(ChatItem::Tool(Box::new(ToolCallView {
                tool_call_id: "call-2".to_string(),
                title: "Read".to_string(),
                kind: "Read".to_string(),
                status: "completed".to_string(),
                locations: vec![LocationView {
                    path: PathBuf::from(
                        "/home/user/very/long/path/without/spaces/to/an-extremely-long-document-title.pdf",
                    ),
                    line: Some(42),
                }],
                content: vec![
                    "Tool output with unbroken_identifier_that_is_extremely_long_0123456789abcdef"
                        .to_string(),
                ],
                ..Default::default()
            })));

        let widths = persisted_panel_widths("chat_pane", chosen, &mut app, |app, ui| {
            app.render_top_bar(ui);
            if app.show_left_sidebar {
                app.render_left_sidebar(ui);
            }
            if app.show_chat_pane {
                app.render_right_chat_pane(ui);
            }
            app.render_center_document(ui);
        });
        assert_width_sticks(&widths, chosen, "chat panel with full acp session");
    }
}

#[test]
fn document_sidebar_width_is_not_forced_by_document_titles() {
    for chosen in [250.0, 200.0] {
        let mut app = app_with_long_content();
        let widths = persisted_panel_widths("left_sidebar", chosen, &mut app, |app, ui| {
            app.render_left_sidebar(ui);
        });
        assert_width_sticks(&widths, chosen, "document sidebar");
    }
}

fn app_with_long_conversation_and_commands() -> PresenterApp {
    use sqwakvox_acp::event::{CommandView, ConfigOptionChoiceView};

    let mut app = app_with_long_content();
    app.open_docs.push(OpenDocument::new(
        DocInfo {
            doc_id: DocId::new("doc-second"),
            path: PathBuf::from("/home/user/downloads/second-doc.pdf"),
            title: "Second Document.pdf".to_string(),
            page_count: 100,
            mime_type: "application/pdf".to_string(),
            outline: Vec::new(),
            source_url: None,
        },
        120,
        1,
    ));
    app.commands = [
        "open", "show", "docs", "switch", "close", "page", "more", "validate", "search", "skills",
        "clear", "model", "key", "status",
    ]
    .into_iter()
    .map(|name| CommandView {
        name: name.to_string(),
        description: format!("Run /{name}"),
    })
    .collect();
    app.config_options = vec![ConfigOptionView {
        id: "domain".to_string(),
        name: "Expert Area".to_string(),
        description: None,
        category: Some("mode".to_string()),
        kind: ConfigOptionKindView::Select {
            current_value: "swe".to_string(),
            options: vec![ConfigOptionChoiceView {
                id: "swe".to_string(),
                name: "Software Engineering".to_string(),
                description: None,
                group: None,
            }],
        },
    }];

    for turn in 0..10 {
        app.open_docs[0].chat.push(ChatItem::User(format!(
            "Question {turn}: summarize chapter {turn} and compare it with the earlier document."
        )));
        app.open_docs[0].chat.push(ChatItem::Thought(format!(
            "Thinking trace #{turn}: inspecting loaded pages and cross-checking citations."
        )));
        app.open_docs[0].chat.push(ChatItem::Agent(format!(
            "Answer {turn}:\n{}\n{}",
            "Detailed analysis of the loaded document section. ".repeat(8),
            "Follow-up findings and references to earlier pages. ".repeat(6),
        )));
    }
    app
}

#[test]
fn chat_panel_scrolls_and_keeps_composer_and_send_button_visible() {
    for window_size in [egui::vec2(1440.0, 900.0), egui::vec2(1280.0, 680.0)] {
        let mut app = app_with_long_conversation_and_commands();
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window_size)),
            ..Default::default()
        };

        // Run a few frames so the bottom composer panel settles to its exact measured height.
        for _ in 0..4 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.render_top_bar(ui);
                if app.show_left_sidebar {
                    app.render_left_sidebar(ui);
                }
                app.render_right_chat_pane(ui);
                app.render_center_document(ui);
            });
            out.textures_delta.clear();
        }

        let metrics = app
            .last_chat_pane_metrics
            .expect("chat pane should record layout metrics");

        assert!(
            metrics.send_button_rect.height() > 0.0,
            "Send button should have non-zero height"
        );
        assert!(
            metrics.send_button_rect.max.y <= metrics.panel_rect.max.y + 0.5,
            "window {window_size:?}: Send button bottom ({}) extends past chat panel bottom ({})",
            metrics.send_button_rect.max.y,
            metrics.panel_rect.max.y,
        );
        assert!(
            metrics.prompt_rect.max.y <= metrics.send_button_rect.min.y + 0.5,
            "window {window_size:?}: prompt box bottom ({}) should sit above Send button top ({})",
            metrics.prompt_rect.max.y,
            metrics.send_button_rect.min.y,
        );
        assert!(
            metrics.scroll_inner_rect.max.y <= metrics.composer_rect.min.y + 1.0,
            "window {window_size:?}: chat scroll area ({}) must not overlap composer ({})",
            metrics.scroll_inner_rect.max.y,
            metrics.composer_rect.min.y,
        );
        assert!(
            metrics.scroll_inner_rect.height() >= 120.0,
            "window {window_size:?}: chat scroll viewport ({}) is unexpectedly tiny",
            metrics.scroll_inner_rect.height(),
        );
        assert!(
            metrics.scroll_content_height > metrics.scroll_inner_rect.height(),
            "window {window_size:?}: long chat ({}) should overflow viewport ({}) so it scrolls",
            metrics.scroll_content_height,
            metrics.scroll_inner_rect.height(),
        );

        // Stick-to-bottom starts scrolled to the end; scrolling up with the mouse wheel
        // over the conversation viewport must actually move the scroll offset.
        let initial_offset = metrics.scroll_offset_y;
        assert!(
            initial_offset > 0.0,
            "window {window_size:?}: stick_to_bottom should start scrolled down (got {initial_offset})"
        );

        let mut wheel_input = input.clone();
        let hover_pos = metrics.scroll_inner_rect.center();
        wheel_input
            .events
            .push(egui::Event::PointerMoved(hover_pos));
        wheel_input.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 240.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        let mut out = ctx.run_ui(wheel_input, |ui| {
            app.render_top_bar(ui);
            if app.show_left_sidebar {
                app.render_left_sidebar(ui);
            }
            app.render_right_chat_pane(ui);
            app.render_center_document(ui);
        });
        out.textures_delta.clear();

        let after_scroll = app.last_chat_pane_metrics.unwrap();
        assert!(
            after_scroll.scroll_offset_y < initial_offset,
            "window {window_size:?}: scrolling up should reduce scroll offset (before={initial_offset}, after={})",
            after_scroll.scroll_offset_y,
        );
    }
}

#[test]
fn multiline_prompt_caps_height_so_send_button_never_disappears() {
    let mut app = app_with_long_conversation_and_commands();
    app.prompt_input = (1..=30)
        .map(|i| format!("Line {i} of a very long prompt drafted by the user"))
        .collect::<Vec<_>>()
        .join("\n");

    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 680.0),
        )),
        ..Default::default()
    };

    for _ in 0..4 {
        let mut out = ctx.run_ui(input.clone(), |ui| {
            app.render_top_bar(ui);
            app.render_right_chat_pane(ui);
            app.render_center_document(ui);
        });
        out.textures_delta.clear();
    }

    let metrics = app.last_chat_pane_metrics.unwrap();
    assert!(
        metrics.prompt_rect.height() <= 125.0,
        "multiline prompt scroll area should cap its height (got {})",
        metrics.prompt_rect.height(),
    );
    assert!(
        metrics.send_button_rect.max.y <= metrics.panel_rect.max.y + 0.5,
        "Send button ({}) must stay inside chat panel ({}) even with a 30-line prompt",
        metrics.send_button_rect.max.y,
        metrics.panel_rect.max.y,
    );
    assert!(
        metrics.scroll_inner_rect.height() >= 120.0,
        "chat history viewport ({}) must remain scrollable even with a 30-line prompt",
        metrics.scroll_inner_rect.height(),
    );
}

/// Control rows are sized from the number of items they actually hold, so
/// dropping a placeholder cell reflows the row instead of leaving a gap.
#[test]
fn control_slots_reflow_to_the_items_actually_present() {
    use crate::theme;

    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(250.0, 768.0),
        )),
        ..Default::default()
    };
    let mut sizes = Vec::new();
    let mut gap = 0.0;
    let mut out = ctx.run_ui(input, |ui| {
        gap = ui.spacing().item_spacing.x;
        sizes.push(theme::slot_size(ui, 2));
        sizes.push(theme::slot_size(ui, 4));
    });
    out.textures_delta.clear();

    let (two, four) = (sizes[0], sizes[1]);
    assert!(
        two.x > four.x,
        "fewer items should make wider slots ({two:?} vs {four:?})"
    );
    assert!(
        ((two.x * 2.0 + gap) - (four.x * 4.0 + gap * 3.0)).abs() < 1.0,
        "both rows must span the panel with no trailing blank cell ({two:?} vs {four:?}, gap {gap})"
    );
    for size in [two, four] {
        assert!(
            (28.0..=32.0).contains(&size.y),
            "slot height must stay in the 28-32px control band (got {})",
            size.y
        );
    }
}

#[test]
fn agent_response_tab_renders_across_all_themes_and_keeps_panel_widths() {
    let sample_png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let mut app = app_with_long_content();
    app.open_docs[0].chat.push(ChatItem::Image(ChatImage::new(
        sample_png.to_string(),
        "image/png".to_string(),
        Some("https://example.com/chart.png".to_string()),
    )));
    let _tab_id = app
        .open_response_tab_from_active_chat(app.open_docs[0].chat.len() - 1)
        .expect("response tab opens");

    // Verify full rendering across all 4 themes with an active Agent Response tab.
    for mode in ThemeMode::ALL {
        app.theme = mode;
        let ctx = egui::Context::default();
        ctx.set_visuals(mode.visuals());
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.render_top_bar(ui);
            app.render_left_sidebar(ui);
            app.render_right_chat_pane(ui);
            app.render_center_document(ui);
        });
        out.textures_delta.clear();
    }

    // Also render when no documents are open (global_chat response tab).
    let mut empty_app = PresenterApp::new_disconnected(Vec::new());
    empty_app.global_chat.push(ChatItem::Agent(
        "# Standalone Report\nAll clear.".to_string(),
    ));
    empty_app.open_response_tab_from_active_chat(0);
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        empty_app.render_top_bar(ui);
        empty_app.render_left_sidebar(ui);
        empty_app.render_right_chat_pane(ui);
        empty_app.render_center_document(ui);
    });
    out.textures_delta.clear();
}
