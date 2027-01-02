//! Does what the host tells and what the buttons of the page ask for.

use serde_json::json;

use super::Overview;
use super::places::{above, file_in, place_of};
use super::protocol::{Message, Open};
use super::read::now_ms;
use super::sample::Sample;
use super::search::Search;
use super::state::{Card, ordered};

impl Overview {
    pub(super) fn take(&mut self, line: &str) {
        let message: Message = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => return self.tell("log", format!("can't read a message: {error}")),
        };
        match message.what.as_str() {
            "window" => {
                self.window = message.window;
                self.search(Search::default());
                self.draw_soon();
            }
            "look" => {
                self.looking = message.looking;
                self.tick();
            }
            "hello" => {
                self.sent.clear();
                self.send();
            }
            "refresh" if self.sample.is_none() => self.search(Search {
                ask: true,
                refresh: true,
                finds: vec![],
            }),
            "sample" => {
                self.sample = self.sample.is_none().then(Sample::new);
                self.select(None);
            }
            "find" => {
                let pr = message.pr.unwrap_or_default();
                if self.name_of(&pr).is_some() {
                    return self.found(&pr);
                }
                // It may just have been named.
                self.search(Search {
                    finds: vec![pr],
                    ..Search::default()
                });
            }
            "show" => {
                self.sample = None;
                self.select(message.pr);
            }
            "tab" => {
                if let Some(tab) = message.tab {
                    self.memory.choose(tab);
                    self.send();
                }
            }
            _ => self.press(&message),
        }
    }

    /// Does what a button of a card or of the bots asks for.
    pub(super) fn press(&mut self, message: &Message) {
        let pr = message.pr.as_ref();
        let Some(pr) = pr else {
            return match message.what.as_str() {
                "switch" => self.toggle(None, &message.bot),
                "reset" => self.reset(None),
                _ => {}
            };
        };
        let Some(card) = self.cards.iter().find(|c| c.pr == *pr) else {
            return;
        };
        match message.what.as_str() {
            "select" => self.select(Some(pr.clone())),
            "switch" => self.toggle(Some(pr), &message.bot),
            "reset" => self.reset(Some(pr)),
            "remove" if card.state.is_ended() => {
                match &mut self.sample {
                    Some(sample) => {
                        sample.removed.insert(pr.clone());
                    }
                    None => self.memory.remove(pr),
                }
                self.send();
            }
            what => {
                if let Some(open) = self.opened(what, card, message.i) {
                    self.tell("open", open);
                }
            }
        }
    }

    /// What a button opens; nothing of the sample data can be.
    pub(super) fn opened(&self, what: &str, card: &Card, i: usize) -> Option<Open> {
        let details = self.shown.as_ref().filter(|(pr, _)| *pr == card.pr);
        let details = details.map(|(_, details)| details);
        let page = |url: Option<&String>| {
            let url = url.filter(|url| url.starts_with("https://"))?;
            Some(Open::Page { url: url.clone() })
        };
        let open = match what {
            "pr" => page(Some(&format!(
                "https://github.com/{}",
                card.pr.replace('#', "/pull/")
            ))),
            "check" => page(details?.checks.rows.get(i)?.url.as_ref()),
            "page" => page(details?.findings.rows.get(i)?.url.as_ref()),
            "finding" => {
                let row = details?.findings.rows.get(i)?;
                let tree = card.trees.first().map(|t| t.path.as_path());
                let file = tree.zip(row.path.as_deref());
                match file.and_then(|(tree, path)| file_in(tree, path)) {
                    Some(path) => Some(Open::File {
                        path,
                        line: row.line.unwrap_or(1),
                    }),
                    None => page(row.url.as_ref()),
                }
            }
            "tree" => Some(Open::Tree {
                path: card.trees.get(i)?.path.clone(),
            }),
            "session" => {
                let session = card.sessions.get(i)?.session.clone();
                Some(Open::Session {
                    place: place_of(&session, &self.parents, self.window.pid),
                    pids: above(session.pid, &self.parents),
                    session,
                })
            }
            _ => return None,
        };
        if self.sample.is_some() {
            return Some(Open::Sample);
        }
        open
    }

    pub(super) fn select(&mut self, pr: Option<String>) {
        self.selected = pr;
        self.failed = None;
        self.send();
    }

    /// The name here of a pull request someone asks for, whatever its case.
    pub(super) fn name_of(&self, pr: &str) -> Option<String> {
        let mut rows = self.rows.iter();
        rows.find(|r| r.pr.eq_ignore_ascii_case(pr))
            .map(|r| r.pr.clone())
    }

    /// Answers a `find`, and shows the one found again if it was removed.
    pub(super) fn found(&mut self, pr: &str) {
        let name = self.name_of(pr).filter(|name| {
            self.memory.restore(name);
            let rows = ordered(&self.rows, &self.reader.entries);
            let state = rows.iter().find(|(row, _)| row.pr == *name);
            state.is_some_and(|(_, state)| {
                let setting = &self.window.keep_merged;
                self.memory.shows(name, *state, setting, now_ms())
            })
        });
        self.tell("found", json!({ "pr": pr, "name": name }));
    }
}
