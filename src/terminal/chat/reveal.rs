//! Frame boundaries refer only to the newest committed turn. The complete
//! text and citations remain in history even if the user skips the animation.
use super::{Duration, Instant, Screen, Span, Style};

pub(in crate::terminal) const INTERVAL: u64 = 36;
const MAX_FRAMES: usize = 18;

pub(super) struct Reveal {
    started: Instant,
    ends: Vec<usize>,
}

impl Reveal {
    pub(super) fn new(body: &str, answer_bytes: usize, animate: bool) -> Option<Self> {
        if !animate || answer_bytes < 64 {
            return None;
        }
        let start = body.find("\n\n")? + 2;
        let answer = body.get(start..start.checked_add(answer_bytes)?)?;
        // Use Ratatui's own grapheme boundaries. Preserve newlines explicitly
        // because styled_graphemes omits line breaks.
        let mut positions = Vec::new();
        let mut at = start;
        for line in answer.split_inclusive('\n') {
            let span = Span::raw(line.trim_end_matches('\n'));
            for grapheme in span.styled_graphemes(Style::default()) {
                at += grapheme.symbol.len();
                positions.push(at);
            }
            if line.ends_with('\n') {
                at += 1;
            }
        }
        if positions.len() < 64 || at != start + answer_bytes {
            return None;
        }
        let step = positions.len().div_ceil(MAX_FRAMES).max(24);
        let ends = (step..positions.len())
            .step_by(step)
            .map(|i| positions[i - 1])
            .collect();
        Some(Self {
            started: Instant::now(),
            ends,
        })
    }

    fn end(&self, elapsed: Duration) -> Option<usize> {
        self.ends
            .get((elapsed.as_millis() / u128::from(INTERVAL)) as usize)
            .copied()
    }
}

impl Screen {
    pub(in crate::terminal) fn visible_body(&self) -> &str {
        self.transcript
            .reveal
            .as_ref()
            .and_then(|r| r.end(r.started.elapsed()))
            .and_then(|end| self.body.get(..end))
            .unwrap_or(&self.body)
    }

    pub(in crate::terminal) fn revealing(&self) -> bool {
        self.visible_body().len() < self.body.len()
    }

    pub(in crate::terminal) fn finish_reveal(&mut self) {
        self.transcript.reveal = None;
    }
}

#[test]
fn skipping_verified_frames_keeps_every_source_and_does_not_edit_the_next_question() {
    use crate::terminal::{App, Event, Focus, Key, KeyEvent, Mod, Runtime};
    let temp = tempfile::tempdir().unwrap();
    let app = App::isolated(temp.path()).unwrap();
    let ws = app.library.create_workspace("one", None).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(Some(ws));
    screen.select(4, &app);
    screen.focus(Focus::Editor);
    screen.insert("next draft");
    let answer = format!("{}\n\n[1] 完整来源", "证据".repeat(200));
    let body = format!("第 1 轮 · 问题\n\n{answer}\n\n已保存的历史");
    let mut reveal = Reveal::new(&body, answer.len(), true).unwrap();
    reveal.started = Instant::now() + Duration::from_secs(5);
    screen.body = body.clone();
    screen.transcript.reveal = Some(reveal);
    assert!(screen.revealing() && !screen.visible_body().contains("完整来源"));
    let key = Event::Key(KeyEvent::new(Key::Char(' '), Mod::NONE));
    assert!(!screen.event(key, &app, &rt).unwrap());
    assert_eq!(screen.visible_body(), body);
    assert_eq!(screen.text(), "next draft");
    assert!(screen.task.is_none());
}

#[test]
fn reviewed_output_frames_preserve_unicode_and_skip_motion_when_requested() {
    let answer = format!("{}\n\n[1] 已核验来源", "e\u{301}👩‍🔬复核\n".repeat(200));
    let body = format!("第 1 轮 · 问题\n\n{answer}\n\n先前的问答");
    let reveal = Reveal::new(&body, answer.len(), true).unwrap();
    assert!(reveal.ends.len() < MAX_FRAMES);
    let mut previous = 0;
    for i in 0..reveal.ends.len() {
        let end = reveal
            .end(Duration::from_millis(i as u64 * INTERVAL))
            .unwrap();
        assert!(end > previous && end < body.len());
        let visible = &body[..end];
        assert!(!visible.ends_with(['e', '👩', '\u{200d}']));
        assert!(!visible.contains("先前的问答"));
        previous = end;
    }
    assert!(reveal.end(Duration::from_secs(1)).is_none());
    assert!(Reveal::new(&body, answer.len(), false).is_none());
    assert!(Reveal::new(&body, 8, true).is_none());
}
