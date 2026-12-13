//! Colors and fonts for the source editor's text, with Markdown's marks dimmed.

use std::ops::Range;

use iced::advanced::text::highlighter::{self, Format};
use iced::font::{Style, Weight};
use iced::{Font, Theme};

use crate::Scheme;

/// How the editor colors its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Syntax {
    #[default]
    Plain,
    Markdown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub syntax: Syntax,
    /// The editor's font, which bold and italic text are drawn in.
    pub font: Font,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mark,
    Heading,
    Strong,
    Emphasis,
    StrongEmphasis,
    Struck,
    Code,
    Link,
    Address,
    Quote,
    Html,
    FrontMatter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Highlight {
    kind: Kind,
    font: Font,
}

/// The block a line starts in, carried from the line before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Text,
    Fence { mark: u8, length: usize },
    FrontMatter,
    Comment,
}

pub struct Highlighter {
    settings: Settings,
    /// The block each line starts in, as far as lines are highlighted.
    blocks: Vec<Block>,
    current: usize,
}

impl highlighter::Highlighter for Highlighter {
    type Settings = Settings;
    type Highlight = Highlight;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Highlight)>;

    fn new(settings: &Settings) -> Self {
        Self {
            settings: settings.clone(),
            blocks: vec![Block::Text],
            current: 0,
        }
    }

    fn update(&mut self, settings: &Settings) {
        *self = Self::new(settings);
    }

    fn change_line(&mut self, line: usize) {
        self.current = self.current.min(line);
        self.blocks.truncate(self.current + 1);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let block = self
            .blocks
            .get(self.current)
            .copied()
            .unwrap_or(Block::Text);
        let (pieces, next) = match self.settings.syntax {
            Syntax::Plain => (Vec::new(), Block::Text),
            Syntax::Markdown => markdown_line(line, block, self.current == 0),
        };
        self.blocks.truncate(self.current + 1);
        self.blocks.push(next);
        self.current += 1;
        let font = self.settings.font;
        let pieces: Pieces = pieces
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .collect();
        (0..pieces.len())
            .map(|index| {
                let (range, kind) = pieces[index].clone();
                let looks = match kind {
                    Kind::Mark => wrapped(&pieces, index).unwrap_or(kind),
                    _ => kind,
                };
                (
                    range,
                    Highlight {
                        kind,
                        font: font_for(looks, font),
                    },
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn current_line(&self) -> usize {
        self.current
    }
}

/// The emphasis the mark at `index` opens or closes.
fn wrapped(pieces: &Pieces, index: usize) -> Option<Kind> {
    let (range, _) = &pieces[index];
    let emphasis =
        |kind: &Kind| matches!(kind, Kind::Strong | Kind::Emphasis | Kind::StrongEmphasis);
    let after = pieces
        .get(index + 1)
        .filter(|(next, kind)| next.start == range.end && emphasis(kind));
    let before = index
        .checked_sub(1)
        .and_then(|last| pieces.get(last))
        .filter(|(last, kind)| last.end == range.start && emphasis(kind));
    after.or(before).map(|(_, kind)| *kind)
}

fn font_for(kind: Kind, font: Font) -> Font {
    match kind {
        Kind::Heading | Kind::Strong => Font {
            weight: Weight::Bold,
            ..font
        },
        Kind::Emphasis => Font {
            style: Style::Italic,
            ..font
        },
        Kind::StrongEmphasis => Font {
            weight: Weight::Bold,
            style: Style::Italic,
            ..font
        },
        _ => font,
    }
}

/// The color and font a highlight draws in.
pub fn format(highlight: &Highlight, theme: &Theme) -> Format<Font> {
    let scheme = Scheme::of(theme);
    let color = match highlight.kind {
        Kind::Mark | Kind::Html => Some(scheme.outline),
        Kind::Heading | Kind::Link => Some(scheme.primary),
        Kind::Code => Some(scheme.tertiary),
        Kind::Address => Some(scheme.secondary),
        Kind::Struck | Kind::Quote | Kind::FrontMatter => Some(scheme.on_surface_variant),
        Kind::Strong | Kind::Emphasis | Kind::StrongEmphasis => None,
    };
    Format {
        color,
        font: Some(highlight.font),
    }
}

type Pieces = Vec<(Range<usize>, Kind)>;

/// The pieces of one line of Markdown, and the block the next line starts in.
fn markdown_line(line: &str, block: Block, first: bool) -> (Pieces, Block) {
    let whole = |kind| vec![(0..line.len(), kind)];
    match block {
        Block::Fence { mark, length } => {
            let trimmed = line.trim_start_matches(' ');
            let run = trimmed.bytes().take_while(|byte| *byte == mark).count();
            let closes =
                line.len() - trimmed.len() < 4 && run >= length && trimmed[run..].trim().is_empty();
            return if closes {
                (whole(Kind::Mark), Block::Text)
            } else {
                (whole(Kind::Code), block)
            };
        }
        Block::FrontMatter => {
            let trimmed = line.trim_end();
            return if trimmed == "---" || trimmed == "..." {
                (whole(Kind::Mark), Block::Text)
            } else {
                (whole(Kind::FrontMatter), block)
            };
        }
        Block::Comment => {
            return match line.find("-->") {
                Some(end) => {
                    let mut pieces = vec![(0..end + 3, Kind::Html)];
                    inline(line, end + 3, None, false, &mut pieces);
                    (pieces, Block::Text)
                }
                None => (whole(Kind::Html), block),
            };
        }
        Block::Text => {}
    }
    if first && line.trim_end() == "---" {
        return (whole(Kind::Mark), Block::FrontMatter);
    }
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent >= 4 {
        let mut pieces = Vec::new();
        inline(line, 0, None, false, &mut pieces);
        return (pieces, Block::Text);
    }
    for mark in *b"`~" {
        let run = trimmed.bytes().take_while(|byte| *byte == mark).count();
        if run >= 3 && !(mark == b'`' && trimmed[run..].contains('`')) {
            return (
                vec![
                    (indent..indent + run, Kind::Mark),
                    (indent + run..line.len(), Kind::Code),
                ],
                Block::Fence { mark, length: run },
            );
        }
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&hashes)
        && trimmed
            .as_bytes()
            .get(hashes)
            .is_none_or(|byte| *byte == b' ' || *byte == b'\t')
    {
        return (
            vec![
                (indent..indent + hashes, Kind::Mark),
                (indent + hashes..line.len(), Kind::Heading),
            ],
            Block::Text,
        );
    }
    if is_break(trimmed) || is_underline(trimmed) {
        return (whole(Kind::Mark), Block::Text);
    }
    if trimmed.starts_with("<!--") {
        return match trimmed.find("-->") {
            Some(_) => (whole(Kind::Html), Block::Text),
            None => (whole(Kind::Html), Block::Comment),
        };
    }
    if trimmed.starts_with('[')
        && let Some(close) = trimmed.find("]:")
    {
        return (
            vec![
                (indent..indent + close + 2, Kind::Link),
                (indent + close + 2..line.len(), Kind::Address),
            ],
            Block::Text,
        );
    }
    let mut pieces = Vec::new();
    let mut position = indent;
    let mut quoted = false;
    loop {
        let rest = &line[position..];
        if rest.starts_with('>') {
            pieces.push((position..position + 1, Kind::Mark));
            position += 1;
            if line[position..].starts_with(' ') {
                position += 1;
            }
            quoted = true;
            continue;
        }
        let bullet = rest
            .as_bytes()
            .first()
            .is_some_and(|byte| matches!(byte, b'-' | b'*' | b'+'))
            && rest.as_bytes().get(1).is_none_or(|byte| *byte == b' ');
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let numbered = (1..=9).contains(&digits)
            && rest
                .as_bytes()
                .get(digits)
                .is_some_and(|byte| matches!(byte, b'.' | b')'))
            && rest
                .as_bytes()
                .get(digits + 1)
                .is_none_or(|byte| *byte == b' ');
        let width = if bullet {
            1
        } else if numbered {
            digits + 1
        } else {
            break;
        };
        pieces.push((position..position + width, Kind::Mark));
        position = (position + width + 1).min(line.len());
        for task in ["[ ] ", "[x] ", "[X] "] {
            if line[position..].starts_with(task) {
                pieces.push((position..position + 3, Kind::Mark));
                position += 4;
                break;
            }
        }
        break;
    }
    let table = trimmed.starts_with('|');
    inline(
        line,
        position,
        quoted.then_some(Kind::Quote),
        table,
        &mut pieces,
    );
    (pieces, Block::Text)
}

fn is_break(trimmed: &str) -> bool {
    let marks: Vec<u8> = trimmed.bytes().filter(|byte| *byte != b' ').collect();
    marks.len() >= 3
        && matches!(marks[0], b'-' | b'*' | b'_')
        && marks.iter().all(|byte| *byte == marks[0])
}

fn is_underline(trimmed: &str) -> bool {
    let trimmed = trimmed.trim_end();
    !trimmed.is_empty() && trimmed.bytes().all(|byte| byte == b'=')
}

/// Marks emphasis, code, links and the like from `from` on; text between them takes `base`.
fn inline(line: &str, from: usize, base: Option<Kind>, table: bool, pieces: &mut Pieces) {
    let bytes = line.as_bytes();
    let mut marked: Pieces = Vec::new();
    let mut index = from;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\\' if bytes.get(index + 1).is_some_and(u8::is_ascii_punctuation) => {
                index += 2;
            }
            b'`' => {
                let run = bytes[index..]
                    .iter()
                    .take_while(|byte| **byte == b'`')
                    .count();
                match closing_run(bytes, index + run, b'`', run) {
                    Some(end) => {
                        marked.push((index..end + run, Kind::Code));
                        index = end + run;
                    }
                    None => index += run,
                }
            }
            b'!' | b'[' => {
                let open = if byte == b'!' { index + 1 } else { index };
                if bytes.get(open) != Some(&b'[') {
                    index += 1;
                    continue;
                }
                let Some(close) = find_byte(bytes, open + 1, b']') else {
                    index += 1;
                    continue;
                };
                match bytes.get(close + 1) {
                    Some(b'(') => match find_byte(bytes, close + 2, b')') {
                        Some(end) => {
                            marked.push((index..open + 1, Kind::Mark));
                            marked.push((open + 1..close, Kind::Link));
                            marked.push((close..close + 1, Kind::Mark));
                            marked.push((close + 1..end + 1, Kind::Address));
                            index = end + 1;
                        }
                        None => index = close + 1,
                    },
                    Some(b'[') => match find_byte(bytes, close + 2, b']') {
                        Some(end) => {
                            marked.push((index..open + 1, Kind::Mark));
                            marked.push((open + 1..close, Kind::Link));
                            marked.push((close..end + 1, Kind::Address));
                            index = end + 1;
                        }
                        None => index = close + 1,
                    },
                    _ => index = close + 1,
                }
            }
            b'<' => {
                let rest = &line[index + 1..];
                let address = ["http://", "https://", "mailto:"]
                    .iter()
                    .any(|scheme| rest.starts_with(scheme));
                let tag = rest
                    .bytes()
                    .next()
                    .is_some_and(|next| next.is_ascii_alphabetic() || next == b'/' || next == b'!');
                match find_byte(bytes, index + 1, b'>') {
                    Some(end) if address => {
                        marked.push((index..end + 1, Kind::Address));
                        index = end + 1;
                    }
                    Some(end) if tag => {
                        marked.push((index..end + 1, Kind::Html));
                        index = end + 1;
                    }
                    _ => index += 1,
                }
            }
            b'*' | b'_' | b'~' => {
                let run = bytes[index..]
                    .iter()
                    .take_while(|next| **next == byte)
                    .count();
                let after = bytes.get(index + run);
                let opens = after.is_some_and(|next| !next.is_ascii_whitespace())
                    && !(byte == b'_' && index > 0 && bytes[index - 1].is_ascii_alphanumeric());
                let wanted = match byte {
                    b'~' if run == 2 => Some(2),
                    b'~' => None,
                    _ => Some(run.min(3)),
                };
                match wanted.filter(|_| opens).and_then(|wanted| {
                    emphasis_close(bytes, index + run, byte, wanted).map(|end| (wanted, end))
                }) {
                    Some((wanted, end)) => {
                        let kind = match (byte, wanted) {
                            (b'~', _) => Kind::Struck,
                            (_, 1) => Kind::Emphasis,
                            (_, 2) => Kind::Strong,
                            _ => Kind::StrongEmphasis,
                        };
                        let open_end = index + wanted;
                        marked.push((index..open_end, Kind::Mark));
                        marked.push((open_end..end, kind));
                        marked.push((end..end + wanted, Kind::Mark));
                        index = end + wanted;
                    }
                    None => index += run,
                }
            }
            b'|' if table => {
                marked.push((index..index + 1, Kind::Mark));
                index += 1;
            }
            _ => index += 1,
        }
    }
    let Some(base) = base else {
        pieces.extend(marked);
        return;
    };
    let mut position = from;
    for (range, kind) in marked {
        if range.start > position {
            pieces.push((position..range.start, base));
        }
        position = range.end;
        pieces.push((range, kind));
    }
    if position < line.len() {
        pieces.push((position..line.len(), base));
    }
}

fn find_byte(bytes: &[u8], from: usize, wanted: u8) -> Option<usize> {
    bytes
        .get(from..)?
        .iter()
        .position(|byte| *byte == wanted)
        .map(|offset| from + offset)
}

/// Where a run of exactly `length` `mark`s starts after `from`.
fn closing_run(bytes: &[u8], from: usize, mark: u8, length: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == mark {
            let run = bytes[index..]
                .iter()
                .take_while(|byte| **byte == mark)
                .count();
            if run == length {
                return Some(index);
            }
            index += run;
        } else {
            index += 1;
        }
    }
    None
}

/// Where emphasis opened with `length` `mark`s closes: a run at least as long, not after a blank.
fn emphasis_close(bytes: &[u8], from: usize, mark: u8, length: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == mark {
            let run = bytes[index..]
                .iter()
                .take_while(|byte| **byte == mark)
                .count();
            let after_text = index > from && !bytes[index - 1].is_ascii_whitespace();
            let intraword = mark == b'_'
                && bytes
                    .get(index + run)
                    .is_some_and(|next| next.is_ascii_alphanumeric());
            if run >= length && after_text && !intraword {
                return Some(index);
            }
            index += run;
        } else {
            index += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &str, block: Block) -> Vec<(&str, Kind)> {
        markdown_line(line, block, false)
            .0
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, kind)| (&line[range], kind))
            .collect()
    }

    #[test]
    fn headings_lists_and_quotes() {
        assert_eq!(
            kinds("## Title", Block::Text),
            vec![("##", Kind::Mark), (" Title", Kind::Heading)]
        );
        assert_eq!(kinds("#hashtag", Block::Text), vec![]);
        assert_eq!(
            kinds("- [x] done", Block::Text),
            vec![("-", Kind::Mark), ("[x]", Kind::Mark)]
        );
        assert_eq!(kinds("12. item", Block::Text), vec![("12.", Kind::Mark)]);
        assert_eq!(
            kinds("> quoted *word*", Block::Text),
            vec![
                (">", Kind::Mark),
                ("quoted ", Kind::Quote),
                ("*", Kind::Mark),
                ("word", Kind::Emphasis),
                ("*", Kind::Mark),
            ]
        );
        assert_eq!(kinds("---", Block::Text), vec![("---", Kind::Mark)]);
        assert_eq!(kinds("* * *", Block::Text), vec![("* * *", Kind::Mark)]);
    }

    #[test]
    fn inline_marks() {
        assert_eq!(
            kinds("a **b** c", Block::Text),
            vec![("**", Kind::Mark), ("b", Kind::Strong), ("**", Kind::Mark)]
        );
        assert_eq!(kinds("snake_case_name", Block::Text), vec![]);
        assert_eq!(kinds("2 * 3 * 4", Block::Text), vec![]);
        assert_eq!(kinds("`x` y", Block::Text), vec![("`x`", Kind::Code)]);
        assert_eq!(
            kinds("see [docs](https://x.y)", Block::Text),
            vec![
                ("[", Kind::Mark),
                ("docs", Kind::Link),
                ("]", Kind::Mark),
                ("(https://x.y)", Kind::Address),
            ]
        );
        assert_eq!(
            kinds("~~old~~", Block::Text),
            vec![
                ("~~", Kind::Mark),
                ("old", Kind::Struck),
                ("~~", Kind::Mark)
            ]
        );
        assert_eq!(
            kinds("<https://x.y>", Block::Text),
            vec![("<https://x.y>", Kind::Address)]
        );
    }

    #[test]
    fn fences_carry_over_lines() {
        let (pieces, block) = markdown_line("```rust", Block::Text, false);
        assert_eq!(
            block,
            Block::Fence {
                mark: b'`',
                length: 3
            }
        );
        assert_eq!(pieces[0], (0..3, Kind::Mark));
        let (pieces, block) = markdown_line("# not a heading", block, false);
        assert_eq!(pieces, vec![(0..15, Kind::Code)]);
        let (_, block) = markdown_line("```", block, false);
        assert_eq!(block, Block::Text);
        let (_, block) = markdown_line("---", Block::Text, true);
        assert_eq!(block, Block::FrontMatter);
        let (_, block) = markdown_line("<!-- open", Block::Text, false);
        assert_eq!(block, Block::Comment);
    }

    #[test]
    fn highlighter_resumes_after_a_change() {
        use highlighter::Highlighter as _;
        let mut highlighter = Highlighter::new(&Settings {
            syntax: Syntax::Markdown,
            font: Font::MONOSPACE,
        });
        let lines = ["```", "# code", "```", "# heading"];
        let kinds: Vec<Vec<Kind>> = lines
            .iter()
            .map(|line| {
                highlighter
                    .highlight_line(line)
                    .map(|(_, highlight)| highlight.kind)
                    .collect()
            })
            .collect();
        assert_eq!(kinds[1], vec![Kind::Code]);
        assert_eq!(kinds[3], vec![Kind::Mark, Kind::Heading]);
        highlighter.change_line(1);
        assert_eq!(highlighter.current_line(), 1);
        let again: Vec<Kind> = highlighter
            .highlight_line("# code")
            .map(|(_, highlight)| highlight.kind)
            .collect();
        assert_eq!(again, vec![Kind::Code]);
    }

    #[test]
    fn marks_take_the_font_of_their_emphasis() {
        use highlighter::Highlighter as _;
        let mut highlighter = Highlighter::new(&Settings {
            syntax: Syntax::Markdown,
            font: Font::MONOSPACE,
        });
        let line = "- **b** *i*";
        let looks: Vec<(&str, Kind, Weight, Style)> = highlighter
            .highlight_line(line)
            .map(|(range, highlight)| {
                (
                    &line[range],
                    highlight.kind,
                    highlight.font.weight,
                    highlight.font.style,
                )
            })
            .collect();
        assert_eq!(
            looks,
            vec![
                ("-", Kind::Mark, Weight::Normal, Style::Normal),
                ("**", Kind::Mark, Weight::Bold, Style::Normal),
                ("b", Kind::Strong, Weight::Bold, Style::Normal),
                ("**", Kind::Mark, Weight::Bold, Style::Normal),
                ("*", Kind::Mark, Weight::Normal, Style::Italic),
                ("i", Kind::Emphasis, Weight::Normal, Style::Italic),
                ("*", Kind::Mark, Weight::Normal, Style::Italic),
            ]
        );
    }
}
