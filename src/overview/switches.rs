//! Switches bots with rlp: for a pull request with its labels, so the gate
//! waits for the same bots, and without one for the checkout.

use super::ask::Output;
use super::entry::{Entry, List, Listed};
use super::protocol::Busy;
use super::{Done, Overview};

/// A switch of bots that runs.
#[derive(Debug)]
pub(super) struct Switch {
    pr: Option<String>,
    /// The bot and what it is switched to, or None for a reset.
    to: Option<(String, &'static str)>,
}

/// The commands of rlp that switch a bot for the checkout. While no list
/// chooses the bots, rlp starts one from the required bots alone: turning one
/// off names the others first, so they stay on.
fn commands(list: &List, name: &str, verb: &str) -> Vec<Vec<String>> {
    let is_auto = |bot: &&Listed| bot.active == "auto";
    let (own, others): (Vec<_>, Vec<_>) = list
        .bots
        .iter()
        .filter(|b| b.is_on())
        .partition(|b| b.bot == name);
    let switch = vec!["bots", verb, "--local", name];
    let names = others.iter().map(|b| b.bot.as_str());
    let keep = ["bots", "on", "--local"].into_iter().chain(names).collect();
    let is_chosen = !list.bots.iter().any(|b| is_auto(&b));
    let all = if verb == "on" || is_chosen || others.is_empty() {
        vec![switch]
    } else if own.iter().any(is_auto) {
        vec![keep]
    } else {
        // A required one is on that list too.
        vec![keep, switch]
    };
    let owned = |args: Vec<&str>| args.into_iter().map(str::to_owned).collect();
    all.into_iter().map(owned).collect()
}

/// Switches a bot of a list, before rlp is asked anew.
fn flip(list: &mut List, name: &str, verb: &str) {
    for bot in list.bots.iter_mut().filter(|b| b.bot == name) {
        verb.clone_into(&mut bot.active);
    }
}

impl Overview {
    pub(super) fn list_of(&self, pr: Option<&String>) -> Option<&List> {
        match pr {
            None => self.plain.as_ref(),
            Some(pr) => self.entries().get(pr)?.list.as_ref(),
        }
    }

    /// Switches a bot: for a pull request with its labels, so the gate waits
    /// for the same bots, and without one for the checkout.
    pub(super) fn toggle(&mut self, pr: Option<&String>, name: &str) {
        let Some(list) = self.list_of(pr) else {
            return;
        };
        let Some(bot) = list.bots.iter().find(|b| b.bot == name) else {
            return;
        };
        let entry = pr.and_then(|pr| self.entries().get(pr));
        // One switch at a time; the pressed bot says so until it is done.
        if self.busy.is_some() || entry.is_some_and(Entry::is_closed) {
            return;
        }
        let verb = if bot.is_on() { "off" } else { "on" };
        let args = match pr {
            None => commands(list, name, verb),
            Some(pr) => vec![["bots", verb, name, "--pr", pr].map(str::to_owned).into()],
        };
        if self.sample.is_some() {
            return self.change_sample(pr, |list| flip(list, name, verb));
        }
        let to = Some((name.to_owned(), verb));
        let pr = pr.cloned();
        self.switch(Switch { pr, to }, args);
    }

    /// Removes the choice of the checkout, so the configuration counts again.
    pub(super) fn reset(&mut self, pr: Option<&String>) {
        let is_local = self.list_of(pr).is_some_and(|l| l.source == "local");
        if !is_local || self.busy.is_some() {
            return;
        }
        if self.sample.is_some() {
            return self.change_sample(pr, |list| "user".clone_into(&mut list.source));
        }
        let args = vec![["bots", "reset", "--local"].map(str::to_owned).into()];
        let pr = pr.cloned();
        self.switch(Switch { pr, to: None }, args);
    }

    /// Changes the list of a pull request of the sample data.
    fn change_sample(&mut self, pr: Option<&String>, change: impl FnMut(&mut List)) {
        let entries = self.sample.as_mut().map(|sample| &mut sample.entries);
        let entry = entries
            .zip(pr)
            .and_then(|(entries, pr)| entries.get_mut(pr));
        let list = entry.and_then(|entry| entry.list.as_mut());
        list.into_iter().for_each(change);
        self.send();
    }

    pub(super) fn switch(&mut self, switch: Switch, commands: Vec<Vec<String>>) {
        let bot = switch
            .to
            .as_ref()
            .map_or(String::new(), |(bot, _)| bot.clone());
        self.busy = Some(Busy {
            pr: switch.pr.clone(),
            bot,
        });
        self.failed = None;
        self.send();
        for args in &commands {
            self.tell("log", format!("rlp {}", args.join(" ")));
        }
        let row = self.rows.iter().find(|r| Some(&r.pr) == switch.pr.as_ref());
        let root = || self.repos.iter().take(1).map(|r| r.root.clone()).collect();
        let cwd = row.map_or_else(root, |row| row.cwd.clone());
        let jobs: Vec<_> = commands.into_iter().map(|c| self.rlp(c, &cwd)).collect();
        self.jobs.push(Box::pin(async move {
            let mut got = Output::default();
            for job in jobs {
                got = job.await;
                if got.code != Some(0) {
                    break;
                }
            }
            Done::Switched(switch, got)
        }));
    }

    pub(super) fn switched(&mut self, switch: Switch, got: &Output) {
        self.busy = None;
        self.failed = (got.code != Some(0)).then(|| got.error());
        self.send();
        if self.failed.is_some() {
            return;
        }
        let Some(pr) = switch.pr else {
            return self.read_plain();
        };
        let Some((name, verb)) = switch.to else {
            // The choice counted for all pull requests of the checkout.
            return self.reader.read_again(&self.rows);
        };
        let entry = self.reader.entries.get_mut(&pr);
        // Gone if the window lost the pull request meanwhile.
        let list = entry.and_then(|entry| entry.list.as_mut());
        if let Some(list) = list {
            flip(list, &name, verb);
        }
        let row = self.rows.iter().filter(|r| r.pr == pr);
        self.reader.read_again(row);
        self.draw_soon();
    }

    /// Reads the bots of the checkout, from the configuration alone. Several
    /// repositories may each have their own.
    pub(super) fn read_plain(&mut self) {
        let [repo] = &self.repos[..] else {
            self.plain = None;
            return;
        };
        let args = ["--json", "bots"].map(str::to_owned).into();
        let job = self.rlp(args, std::slice::from_ref(&repo.root));
        self.jobs.push(Box::pin(async { Done::Plain(job.await) }));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn switching_a_bot_of_the_checkout_keeps_the_others() {
        let mut list: List = serde_json::from_value(json!({ "bots": [
            { "bot": "a", "active": "auto" }, { "bot": "b", "active": "auto" }, { "bot": "c", "active": "off" },
        ] }))
        .unwrap();
        let text = |list: &List, name, verb| {
            let all = commands(list, name, verb);
            all.iter().map(|c| c.join(" ")).collect::<Vec<_>>()
        };
        assert_eq!(text(&list, "a", "off"), ["bots on --local b"]);
        assert_eq!(text(&list, "c", "on"), ["bots on --local c"]);
        // Required, beside one that is on by itself.
        flip(&mut list, "a", "on");
        let both = ["bots on --local b", "bots off --local a"];
        assert_eq!(text(&list, "a", "off"), both);
        // Chosen by a list.
        flip(&mut list, "b", "on");
        assert_eq!(text(&list, "a", "off"), ["bots off --local a"]);
    }
}
