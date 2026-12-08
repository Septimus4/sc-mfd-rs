//! Game packs: what one game's support is made of, as data, so the app and the drivers stay the same for every game.
//! A pack names its signals in plain words, and gives ready-made choices for each window (built from those signals),
//! so people pick from a list in the editor rather than write a binding. Star Citizen's is built in
//! (assets/games/star-citizen.json); packs from a `games` folder come later. A pack never holds code: whatever is
//! wrong in one is listed in `problems`, and the rest of it still works.
use crate::expr;
use crate::util::Json;
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct SignalInfo {
    /// `ship.speed`; `power.*` for a family whose names the game gives (`power.SHLD`)
    pub name: String,
    pub title: String,
    pub unit: String,
    pub group: String,
    /// "number", "on/off" or "text"
    pub kind: String,
}

/// A ready-made binding. In an id ending in `*` (`power:*`), the `*` in the rest stands for the part after the colon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub id: String,
    pub title: String,
    /// the letters the window shows (the scratchpad's two, an option's four)
    pub text: String,
    /// what it shows, as a binding ("" for nothing)
    pub value: String,
    /// when its light is on, as a binding ("" for never)
    pub lit: String,
}

#[derive(Clone, Debug, Default)]
pub struct Window {
    pub default: Vec<String>,
    pub choices: Vec<Choice>,
}

impl Window {
    /// The choice with this id; `power:SHLD` is made from `power:*`.
    pub fn choice(&self, id: &str) -> Option<Choice> {
        if let Some(c) = self.choices.iter().find(|c| c.id == id && !c.id.ends_with('*')) {
            return Some(c.clone());
        }
        let (family, part) = id.split_once(':')?;
        let ok = !part.is_empty() && part.len() <= 32 && part.chars().all(|c| c.is_alphanumeric() || c == '_');
        let c = self.choices.iter().find(|c| ok && c.id == format!("{family}:*"))?;
        let put = |s: &str| s.replace('*', part);
        // in a binding, only a name's last part is the family's: `power.*` (a `*` alone multiplies)
        let name = |s: &str| s.replace(".*", &format!(".{part}"));
        Some(Choice {
            id: id.to_string(),
            title: put(&c.title),
            text: put(&c.text).to_uppercase(),
            value: name(&c.value),
            lit: name(&c.lit),
        })
    }

    pub fn default_at(&self, i: usize) -> String {
        self.default.get(i).cloned().unwrap_or_else(|| "none".into())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub about: String,
    pub groups: Vec<String>,
    pub signals: Vec<SignalInfo>,
    pub scratchpad: Window,
    pub options: Window,
    pub comm: Window,
    /// when each ECAM key lamp is lit: its own choices, then the UFC option windows'
    pub lamps: Window,
    /// what the FCU's and EFIS's glass windows show (the UFC scratchpad's choices), and their button lamps (the ECAM's)
    pub fcu_numbers: Window,
    pub fcu_lamps: Window,
    /// what's wrong in it, in words for the editor
    pub problems: Vec<String>,
}

fn s(v: &Json) -> String {
    v.as_str().unwrap_or("").to_string()
}

impl Pack {
    pub fn from_json(j: &Json) -> Pack {
        let mut p = Pack {
            id: s(&j["id"]),
            name: s(&j["name"]),
            about: s(&j["about"]),
            groups: j["groups"].as_array().into_iter().flatten().map(s).collect(),
            ..Default::default()
        };
        if p.id.is_empty() || p.name.is_empty() {
            p.problems.push("it has no \"id\" or \"name\"".into());
        }
        for v in j["signals"].as_array().into_iter().flatten() {
            let name = s(&v["name"]);
            if name.is_empty() {
                p.problems.push("a signal has no name".into());
                continue;
            }
            p.signals.push(SignalInfo {
                title: s(&v["title"]),
                unit: s(&v["unit"]),
                group: s(&v["group"]),
                kind: v["type"].as_str().unwrap_or("number").to_string(),
                name,
            });
        }
        let ufc = &j["ufc"];
        p.scratchpad = p.window(&ufc["scratchpad"], "UFC scratchpad", "label", 2);
        p.options = p.window(&ufc["options"], "UFC option", "text", 4);
        p.comm = p.window(&ufc["comm"], "UFC COMM", "", 0);
        let mut lamps = p.window_with(&j["ecam"]["lamps"], "ECAM lamp", "", 0, &p.options.choices.clone());
        lamps.choices.dedup_by(|a, b| a.id == b.id);
        p.lamps = lamps;
        p.fcu_numbers = p.window_with(&j["fcu"]["numbers"], "FCU window", "label", 0, &p.scratchpad.choices.clone());
        p.fcu_lamps = p.window_with(&j["fcu"]["lamps"], "FCU lamp", "", 0, &p.lamps.choices.clone());
        p
    }

    fn window(&mut self, j: &Json, what: &str, text_key: &str, letters: usize) -> Window {
        self.window_with(j, what, text_key, letters, &[])
    }

    /// A window whose list goes on with `more` (choices already checked) after its own.
    fn window_with(&mut self, j: &Json, what: &str, text_key: &str, letters: usize, more: &[Choice]) -> Window {
        let default = match &j["default"] {
            Json::Array(a) => a.iter().map(s).collect(),
            Json::String(d) => vec![d.clone()],
            _ => Vec::new(),
        };
        let mut w = Window { default, ..Default::default() };
        for v in j["choices"].as_array().into_iter().flatten() {
            let c = Choice {
                id: s(&v["id"]),
                title: s(&v["title"]),
                text: s(&v[text_key]),
                value: s(&v["value"]),
                lit: s(&v["lit"]),
            };
            if c.id.is_empty() {
                self.problems.push(format!("a {what} choice has no id"));
                continue;
            }
            if letters > 0 && c.text.chars().count() > letters && c.text != "*" {
                self.problems.push(format!("{what} choice {}: {:?} is more than {letters} letters", c.id, c.text));
            }
            for (key, src) in [("value", &c.value), ("lit", &c.lit)] {
                let src = src.replace(".*", ".X");
                if let Err(e) = (!src.is_empty()).then(|| expr::parse(&src)).transpose() {
                    self.problems.push(format!("{what} choice {}: its {key} can't be read: {e}", c.id));
                }
            }
            w.choices.push(c);
        }
        let has_none = w.choices.iter().any(|c| c.id == "none");
        w.choices.extend(more.iter().filter(|c| !(has_none && c.id == "none")).cloned());
        for d in &w.default {
            if w.choice(d).is_none() {
                self.problems.push(format!("the {what} default {d:?} isn't one of its choices"));
            }
        }
        w
    }

    /// Whether the pack lists this signal (or its family: `power.SHLD` is `power.*`).
    pub fn knows(&self, name: &str) -> bool {
        self.signals.iter().any(|i| match i.name.strip_suffix('*') {
            Some(prefix) => name.len() > prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix),
            None => i.name.eq_ignore_ascii_case(name),
        })
    }
}

/// The built-in Star Citizen pack.
pub fn star_citizen() -> &'static Pack {
    static PACK: OnceLock<Pack> = OnceLock::new();
    PACK.get_or_init(|| {
        let j: Json = serde_json::from_str(include_str!("../assets/games/star-citizen.json")).unwrap_or_default();
        let p = Pack::from_json(&j);
        for e in &p.problems {
            log::warn!("game pack {}: {e}", p.id);
        }
        p
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_star_citizen_pack_reads_cleanly() {
        let p = star_citizen();
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        assert_eq!(p.name, "Star Citizen");
        assert!(p.knows("ship.speed") && p.knows("power.SHLD") && p.knows("Ship.Speed"));
        assert!(!p.knows("ship.sped") && !p.knows("power."));
        assert!(p.signals.iter().all(|s| p.groups.contains(&s.group)), "a signal's group isn't listed");
        for w in [&p.scratchpad, &p.options, &p.comm] {
            for c in &w.choices {
                let mut names = Vec::new();
                for src in [&c.value, &c.lit] {
                    if !src.is_empty() {
                        expr::parse(&src.replace(".*", ".X")).unwrap().names(&mut names);
                    }
                }
                for n in names {
                    assert!(
                        p.knows(&n.replace(".X", ".SHLD")),
                        "choice {} reads {n}, which the pack doesn't list",
                        c.id
                    );
                }
            }
        }
    }

    #[test]
    fn a_family_choice_is_made_for_its_member() {
        let c = star_citizen().options.choice("power:shld").unwrap();
        assert_eq!((c.text.as_str(), c.lit.as_str(), c.title.as_str()), ("SHLD", "power.shld", "Power: shld on"));
        assert!(star_citizen().options.choice("power:").is_none());
        assert!(star_citizen().options.choice("power:a b").is_none());
        assert!(star_citizen().options.choice("power:*").is_none());
    }

    #[test]
    fn mistakes_in_a_pack_are_listed() {
        let p = Pack::from_json(&serde_json::json!({
            "id": "x", "name": "X",
            "ufc": {"options": {"default": ["nope"], "choices": [{"id": "a", "text": "TOOLONG", "lit": "round("}]}}
        }));
        assert_eq!(p.problems.len(), 3, "{:?}", p.problems);
    }
}
