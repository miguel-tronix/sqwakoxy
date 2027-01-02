use eframe::egui::{self, Color32};

pub const BAR_RED: Color32 = Color32::from_rgb(239, 83, 80);
pub const BAR_GREEN: Color32 = Color32::from_rgb(102, 187, 106);
pub const BAR_BLUE: Color32 = Color32::from_rgb(79, 195, 247);
pub const BAR_ORANGE: Color32 = Color32::from_rgb(255, 167, 38);
pub const BAR_YELLOW: Color32 = Color32::from_rgb(255, 213, 79);
pub const BAR_PURPLE: Color32 = Color32::from_rgb(186, 104, 200);
pub const BAR_BROWN: Color32 = Color32::from_rgb(161, 136, 127);
pub const BAR_TEAL: Color32 = Color32::from_rgb(38, 198, 218);
pub const BAR_SLATE: Color32 = Color32::from_rgb(120, 130, 145);
pub const BAR_LIGHT: Color32 = Color32::from_rgb(210, 215, 223);
pub const BAR_TRACK: Color32 = Color32::from_rgb(100, 110, 125);
pub(super) const FENCE_COLOR: Color32 = Color32::from_rgb(130, 140, 155);

#[derive(Clone, Copy, Debug)]
pub(super) struct ChartPalette {
    pub(super) red: Color32,
    green: Color32,
    blue: Color32,
    orange: Color32,
    yellow: Color32,
    purple: Color32,
    brown: Color32,
    teal: Color32,
    slate: Color32,
    light: Color32,
    track: Color32,
    fence: Color32,
}

impl ChartPalette {
    pub(super) const DARK: Self = Self {
        red: BAR_RED,
        green: BAR_GREEN,
        blue: BAR_BLUE,
        orange: BAR_ORANGE,
        yellow: BAR_YELLOW,
        purple: BAR_PURPLE,
        brown: BAR_BROWN,
        teal: BAR_TEAL,
        slate: BAR_SLATE,
        light: BAR_LIGHT,
        track: BAR_TRACK,
        fence: FENCE_COLOR,
    };

    pub(super) const LIGHT: Self = Self {
        red: Color32::from_rgb(198, 40, 40),
        green: Color32::from_rgb(46, 125, 50),
        blue: Color32::from_rgb(2, 119, 189),
        orange: Color32::from_rgb(230, 81, 0),
        yellow: Color32::from_rgb(183, 121, 0),
        purple: Color32::from_rgb(123, 31, 162),
        brown: Color32::from_rgb(109, 76, 65),
        teal: Color32::from_rgb(0, 131, 143),
        slate: Color32::from_rgb(84, 96, 110),
        light: Color32::from_rgb(144, 154, 168),
        track: Color32::from_rgb(176, 184, 196),
        fence: Color32::from_rgb(110, 120, 135),
    };

    pub(super) fn for_dark_mode(dark_mode: bool) -> Self {
        if dark_mode { Self::DARK } else { Self::LIGHT }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BarPolarity {
    Negative,
    Positive,
}

pub(super) fn render_chat_text(ui: &mut egui::Ui, text: &str, small: bool, dark_mode: bool) {
    let default_color = ui.visuals().text_color();
    let prop_font = if small {
        egui::TextStyle::Small.resolve(ui.style())
    } else {
        egui::TextStyle::Body.resolve(ui.style())
    };
    let mono_font = if small {
        egui::FontId::monospace(prop_font.size)
    } else {
        egui::TextStyle::Monospace.resolve(ui.style())
    };
    let palette = ChartPalette::for_dark_mode(dark_mode);
    let job =
        build_chat_layout_job_with_palette(text, default_color, prop_font, mono_font, palette);
    ui.label(job);
}

#[cfg(test)]
pub(super) fn build_chat_layout_job_with_fonts(
    text: &str,
    default_color: Color32,
    prop_font: egui::FontId,
    mono_font: egui::FontId,
) -> egui::text::LayoutJob {
    build_chat_layout_job_with_palette(
        text,
        default_color,
        prop_font,
        mono_font,
        ChartPalette::DARK,
    )
}

pub(super) fn build_chat_layout_job_with_palette(
    text: &str,
    default_color: Color32,
    prop_font: egui::FontId,
    mono_font: egui::FontId,
    palette: ChartPalette,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let clean_lines: Vec<String> = raw_lines.iter().map(|line| strip_ansi(line)).collect();
    let mut in_code_block = false;

    let mut current_format: Option<(egui::FontId, Color32)> = None;
    let mut buffer = String::new();

    let flush = |job: &mut egui::text::LayoutJob,
                 buf: &mut String,
                 fmt: Option<(egui::FontId, Color32)>| {
        if !buf.is_empty() {
            if let Some((font_id, color)) = fmt {
                job.append(
                    buf,
                    0.0,
                    egui::TextFormat {
                        font_id,
                        color,
                        ..Default::default()
                    },
                );
            }
            buf.clear();
        }
    };

    let push_char = |job: &mut egui::text::LayoutJob,
                     buf: &mut String,
                     cur_fmt: &mut Option<(egui::FontId, Color32)>,
                     font_id: &egui::FontId,
                     color: Color32,
                     ch: char| {
        let target = (font_id.clone(), color);
        if cur_fmt.as_ref() != Some(&target) {
            flush(job, buf, cur_fmt.clone());
            *cur_fmt = Some(target);
        }
        buf.push(ch);
    };

    for (line_idx, raw_line) in raw_lines.iter().enumerate() {
        let clean = &clean_lines[line_idx];
        let trimmed = clean.trim();
        let is_fence = trimmed.starts_with("```");

        let next_is_divider = clean_lines
            .get(line_idx + 1)
            .is_some_and(|next| is_divider_line(next));
        let use_mono = in_code_block
            || is_fence
            || is_chart_or_table_line(clean)
            || (next_is_divider && !trimmed.is_empty());
        let line_font = if use_mono { &mono_font } else { &prop_font };

        if is_fence {
            for ch in clean.chars() {
                push_char(
                    &mut job,
                    &mut buffer,
                    &mut current_format,
                    line_font,
                    palette.fence,
                    ch,
                );
            }
            in_code_block = !in_code_block;
        } else if !in_code_block
            && !use_mono
            && !raw_line.contains('\x1b')
            && is_markdown_rule(trimmed)
        {
            flush(&mut job, &mut buffer, current_format.take());
            job.append(
                "────────────────────────",
                0.0,
                egui::TextFormat {
                    font_id: prop_font.clone(),
                    color: palette.fence,
                    ..Default::default()
                },
            );
        } else if !in_code_block
            && !use_mono
            && !raw_line.contains('\x1b')
            && let Some((level, heading_text)) = parse_markdown_heading(trimmed)
        {
            flush(&mut job, &mut buffer, current_format.take());
            let bump = match level {
                1 => 4.0,
                2 => 2.5,
                3 => 1.5,
                _ => 0.5,
            };
            let heading_font = egui::FontId::new(prop_font.size + bump, prop_font.family.clone());
            append_markdown_spans(
                &mut job,
                heading_text,
                &heading_font,
                &mono_font,
                strong_text_color(default_color),
                palette,
            );
        } else if !in_code_block
            && !use_mono
            && !raw_line.contains('\x1b')
            && !has_special_chart_chars(clean)
            && has_inline_markdown(clean)
        {
            flush(&mut job, &mut buffer, current_format.take());
            append_markdown_spans(
                &mut job,
                clean,
                &prop_font,
                &mono_font,
                default_color,
                palette,
            );
        } else {
            append_styled_line(
                raw_line,
                clean,
                in_code_block,
                default_color,
                palette,
                line_font,
                &mut |ch, color| {
                    push_char(
                        &mut job,
                        &mut buffer,
                        &mut current_format,
                        line_font,
                        color,
                        ch,
                    );
                },
            );
        }

        if line_idx + 1 < raw_lines.len() {
            push_char(
                &mut job,
                &mut buffer,
                &mut current_format,
                line_font,
                default_color,
                '\n',
            );
        }
    }

    flush(&mut job, &mut buffer, current_format);
    job
}

pub(super) fn append_styled_line<F>(
    raw_line: &str,
    clean_line: &str,
    in_code_block: bool,
    default_color: Color32,
    palette: ChartPalette,
    _font_id: &egui::FontId,
    emit: &mut F,
) where
    F: FnMut(char, Color32),
{
    let parsed = parse_ansi_chars(raw_line, palette);
    let chars: Vec<char> = parsed.iter().map(|(ch, _)| *ch).collect();
    let has_primary_filled = chars.iter().copied().any(is_primary_filled_bar_char);
    let promote_hollow =
        !has_primary_filled && should_promote_hollow_squares(&chars, clean_line, in_code_block);
    let line_polarity = detect_line_number_polarity(clean_line);
    let is_markdown_table_row = clean_line.trim_start().starts_with('|');

    let mut i = 0;
    while i < chars.len() {
        let (ch, ansi_color) = parsed[i];

        if let Some((replacement, sym_color)) = explicit_colored_symbol(ch, palette) {
            emit(replacement, ansi_color.unwrap_or(sym_color));
            i += 1;
            continue;
        }

        if is_bar_run_char(ch, has_primary_filled, promote_hollow) {
            let run_start = i;
            while i < chars.len()
                && explicit_colored_symbol(chars[i], palette).is_none()
                && is_bar_run_char(chars[i], has_primary_filled, promote_hollow)
            {
                i += 1;
            }
            let run_end = i;
            let run_slice = &chars[run_start..run_end];

            if is_sparkline_run(run_slice) {
                for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                    let spark_color = match run_ch {
                        '▁' | '▂' => palette.blue,
                        '▃' | '▄' | '▅' => palette.teal,
                        '▆' | '▇' | '█' => palette.green,
                        _ => palette.blue,
                    };
                    emit(run_ch, run_ansi.unwrap_or(spark_color));
                }
                continue;
            }

            let touch_left_of_axis = matches!(chars.get(run_end), Some('|' | '│'))
                && (run_start == 0 || !matches!(chars.get(run_start - 1), Some('|' | '│')))
                && (!is_markdown_table_row
                    || chars.get(run_end + 1).is_some_and(|&next| {
                        is_bar_run_char(next, has_primary_filled, promote_hollow)
                            || explicit_colored_symbol(next, palette).is_some()
                    })
                    || line_polarity == Some(BarPolarity::Negative));

            let touch_right_of_axis = run_start > 0
                && matches!(chars.get(run_start - 1), Some('|' | '│'))
                && !matches!(chars.get(run_end), Some('|' | '│'))
                && (!is_markdown_table_row
                    || run_start >= 2 && chars[run_start - 2] != ' '
                    || line_polarity == Some(BarPolarity::Positive));

            let run_color = if touch_left_of_axis {
                palette.red
            } else if touch_right_of_axis {
                palette.green
            } else {
                match line_polarity {
                    Some(BarPolarity::Negative) => palette.red,
                    Some(BarPolarity::Positive) => palette.green,
                    None => palette.blue,
                }
            };

            for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                if is_hollow_or_shade_track(run_ch) {
                    if has_primary_filled {
                        emit(run_ch, run_ansi.unwrap_or(palette.track));
                    } else if is_hollow_square(run_ch) && promote_hollow {
                        emit('█', run_ansi.unwrap_or(run_color));
                    } else {
                        emit(run_ch, run_ansi.unwrap_or(run_color));
                    }
                } else {
                    emit(run_ch, run_ansi.unwrap_or(run_color));
                }
            }
            continue;
        }

        emit(ch, ansi_color.unwrap_or(default_color));
        i += 1;
    }
}

pub(super) fn explicit_colored_symbol(ch: char, palette: ChartPalette) -> Option<(char, Color32)> {
    match ch {
        // Colored emoji squares (U+1F7E5..U+1F7EB, U+2B1B, U+2B1C)
        '🟥' => Some(('█', palette.red)),
        '🟧' => Some(('█', palette.orange)),
        '🟨' => Some(('█', palette.yellow)),
        '🟩' => Some(('█', palette.green)),
        '🟦' => Some(('█', palette.blue)),
        '🟪' => Some(('█', palette.purple)),
        '🟫' => Some(('█', palette.brown)),
        '⬛' => Some(('█', palette.slate)),
        '⬜' => Some(('█', palette.light)),
        // Colored emoji circles (U+1F534, U+1F535, U+1F7E0..U+1F7E4, U+26AA, U+26AB)
        '🔴' => Some(('●', palette.red)),
        '🟠' => Some(('●', palette.orange)),
        '🟡' => Some(('●', palette.yellow)),
        '🟢' => Some(('●', palette.green)),
        '🔵' => Some(('●', palette.blue)),
        '🟣' => Some(('●', palette.purple)),
        '🟤' => Some(('●', palette.brown)),
        '⚫' => Some(('●', palette.slate)),
        '⚪' => Some(('●', palette.light)),
        // Check / cross symbols missing from bundled fonts
        '✓' => Some(('✔', palette.green)),
        '✗' | '✘' => Some(('✖', palette.red)),
        _ => None,
    }
}

pub(super) fn is_primary_filled_bar_char(ch: char) -> bool {
    matches!(
        ch,
        '█' | '▉' | '▊' | '▋' | '▌' | '▍' | '▎' | '▏' | '▐' | '▀' | '▁'
            ..='▇' | '▓' | '■' | '▪' | '▬' | '▰' | '▮' | '◼' | '◾'
    )
}

pub(super) fn is_hollow_square(ch: char) -> bool {
    matches!(ch, '□' | '▫' | '▱' | '▯' | '◻' | '◽' | '\u{FFFD}')
}

pub(super) fn is_hollow_or_shade_track(ch: char) -> bool {
    is_hollow_square(ch) || matches!(ch, '░' | '▒')
}

pub(super) fn is_bar_run_char(ch: char, has_primary_filled: bool, promote_hollow: bool) -> bool {
    is_primary_filled_bar_char(ch)
        || matches!(ch, '░' | '▒')
        || (is_hollow_square(ch) && (has_primary_filled || promote_hollow))
}

pub(super) fn should_promote_hollow_squares(
    chars: &[char],
    clean_line: &str,
    in_code_block: bool,
) -> bool {
    let hollow_count = chars
        .iter()
        .copied()
        .filter(|&c| is_hollow_square(c))
        .count();
    if hollow_count == 0 {
        return false;
    }
    for idx in 0..chars.len() {
        if !is_hollow_square(chars[idx]) {
            continue;
        }
        // Consecutive sequence of 2+ hollow squares (e.g. `□□`)
        if idx + 1 < chars.len() && is_hollow_square(chars[idx + 1]) {
            return true;
        }
        // Immediately adjacent to an axis pipe (e.g. `□|` or `|□`)
        let prev_is_pipe = idx > 0 && matches!(chars[idx - 1], '|' | '│');
        let next_is_pipe = idx + 1 < chars.len() && matches!(chars[idx + 1], '|' | '│');
        if prev_is_pipe || next_is_pipe {
            return true;
        }
    }
    let trimmed = clean_line.trim_start();
    let is_leading_checkbox = trimmed.starts_with(is_hollow_square)
        || trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .is_some_and(|rest| rest.starts_with(is_hollow_square));
    !is_leading_checkbox && (clean_line.contains('%') || in_code_block)
}

pub(super) fn is_sparkline_run(run: &[char]) -> bool {
    if !run.iter().all(|&c| matches!(c, '▁'..='█')) {
        return false;
    }
    let has_sub_full = run.iter().any(|&c| matches!(c, '▁'..='▆'));
    if !has_sub_full {
        return false;
    }
    if run.len() == 1 {
        return true;
    }
    let first = run[0];
    run.iter().any(|&c| c != first)
}

pub(super) fn detect_line_number_polarity(line: &str) -> Option<BarPolarity> {
    let chars: Vec<char> = line.chars().collect();
    let mut has_neg = false;
    let mut has_pos = false;

    for i in 0..chars.len() {
        let ch = chars[i];
        if matches!(ch, '-' | '−' | '+') {
            let valid_boundary =
                i == 0 || matches!(chars[i - 1], ' ' | '\t' | '(' | '[' | '|' | '│' | ':' | '=');
            if !valid_boundary {
                continue;
            }
            let mut next_idx = i + 1;
            if next_idx < chars.len() && matches!(chars[next_idx], '$' | '€' | '£' | '¥') {
                next_idx += 1;
            }
            if next_idx < chars.len() && chars[next_idx].is_ascii_digit() {
                if ch == '+' {
                    has_pos = true;
                } else {
                    has_neg = true;
                }
            }
        }
    }

    match (has_neg, has_pos) {
        (true, false) => Some(BarPolarity::Negative),
        (false, true) => Some(BarPolarity::Positive),
        _ => None,
    }
}

pub(super) fn is_divider_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.chars().count() < 4 {
        return false;
    }
    let dash_count = trimmed
        .chars()
        .filter(|&c| matches!(c, '-' | '=' | '─' | '═'))
        .count();
    dash_count >= 4
        && trimmed.chars().all(|c| {
            matches!(
                c,
                '-' | '=' | '─' | '═' | '+' | '|' | '│' | '┼' | '╬' | ':' | ' '
            )
        })
}

pub(super) fn is_chart_or_table_line(line: &str) -> bool {
    if is_divider_line(line) {
        return true;
    }
    if line.chars().any(|c| {
        matches!(c, '\u{2500}'..='\u{259F}')
            || is_primary_filled_bar_char(c)
            || is_hollow_square(c)
            || explicit_colored_symbol(c, ChartPalette::DARK).is_some()
    }) {
        return true;
    }
    let trimmed = line.trim();
    (trimmed.contains('|') || trimmed.contains('│'))
        && (trimmed.starts_with('|') || trimmed.starts_with('│') || trimmed.contains("  "))
}

pub(super) fn strip_ansi(input: &str) -> String {
    parse_ansi_chars(input, ChartPalette::DARK)
        .into_iter()
        .map(|(c, _)| c)
        .collect()
}

pub(super) fn parse_ansi_chars(input: &str, palette: ChartPalette) -> Vec<(char, Option<Color32>)> {
    let mut out = Vec::with_capacity(input.len());
    let mut active_color: Option<Color32> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            let _ = chars.next(); // consume '['
            let mut params = String::new();
            let mut final_byte = None;
            while let Some(&c) = chars.peek() {
                let _ = chars.next();
                if ('@'..='~').contains(&c) {
                    final_byte = Some(c);
                    break;
                }
                params.push(c);
            }
            if final_byte == Some('m') {
                apply_sgr_params(&params, &mut active_color, palette);
            }
            continue;
        }
        if matches!(ch, '\u{FE0E}' | '\u{FE0F}') {
            continue;
        }
        out.push((ch, active_color));
    }
    out
}

pub(super) fn apply_sgr_params(
    params: &str,
    active_color: &mut Option<Color32>,
    palette: ChartPalette,
) {
    if params.is_empty() {
        *active_color = None;
        return;
    }
    let nums: Vec<u16> = params
        .split(';')
        .filter_map(|p| p.trim().parse::<u16>().ok())
        .collect();
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 | 39 => *active_color = None,
            31 | 91 => *active_color = Some(palette.red),
            32 | 92 => *active_color = Some(palette.green),
            33 | 93 => *active_color = Some(palette.yellow),
            34 | 94 => *active_color = Some(palette.blue),
            35 | 95 => *active_color = Some(palette.purple),
            36 | 96 => *active_color = Some(palette.teal),
            37 | 97 => *active_color = Some(palette.light),
            90 => *active_color = Some(palette.slate),
            38 if i + 4 < nums.len() && nums[i + 1] == 2 => {
                *active_color = Some(Color32::from_rgb(
                    nums[i + 2] as u8,
                    nums[i + 3] as u8,
                    nums[i + 4] as u8,
                ));
                i += 5;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

fn strong_text_color(default_color: Color32) -> Color32 {
    if default_color.r() > 128 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn is_markdown_rule(trimmed: &str) -> bool {
    matches!(trimmed, "---" | "***" | "___")
}

fn parse_markdown_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=4).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        Some((hashes as u8, trimmed[hashes + 1..].trim_start()))
    } else {
        None
    }
}

fn has_special_chart_chars(line: &str) -> bool {
    line.chars().any(|ch| {
        explicit_colored_symbol(ch, ChartPalette::DARK).is_some()
            || is_primary_filled_bar_char(ch)
            || is_hollow_or_shade_track(ch)
    })
}

fn has_inline_markdown(line: &str) -> bool {
    line.contains("**") || line.contains('`') || line.contains('*')
}

fn append_markdown_spans(
    job: &mut egui::text::LayoutJob,
    line: &str,
    prop_font: &egui::FontId,
    mono_font: &egui::FontId,
    default_color: Color32,
    palette: ChartPalette,
) {
    let bold_color = strong_text_color(default_color);
    let code_bg = Color32::from_rgba_unmultiplied(128, 128, 128, 32);
    let mut rest = line;

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("`")
            && let Some(end) = after.find('`')
            && end > 0
        {
            job.append(
                &after[..end],
                0.0,
                egui::TextFormat {
                    font_id: mono_font.clone(),
                    color: palette.teal,
                    background: code_bg,
                    ..Default::default()
                },
            );
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            job.append(
                &after[..end],
                0.0,
                egui::TextFormat {
                    font_id: prop_font.clone(),
                    color: bold_color,
                    ..Default::default()
                },
            );
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && !after.starts_with('*')
            && !after.starts_with(' ')
            && let Some(end) = after.find('*')
            && end > 0
        {
            job.append(
                &after[..end],
                0.0,
                egui::TextFormat {
                    font_id: prop_font.clone(),
                    color: default_color,
                    italics: true,
                    ..Default::default()
                },
            );
            rest = &after[end + 1..];
            continue;
        }

        // Advance to the next potential markdown delimiter (at least one char).
        let first_len = rest.chars().next().map_or(0, char::len_utf8);
        let next_del = rest[first_len..]
            .find(['`', '*'])
            .map_or(rest.len(), |idx| first_len + idx);
        job.append(
            &rest[..next_del],
            0.0,
            egui::TextFormat {
                font_id: prop_font.clone(),
                color: default_color,
                ..Default::default()
            },
        );
        rest = &rest[next_del..];
    }
}
