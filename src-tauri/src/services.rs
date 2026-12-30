//! Who turns speech into text, and who cleans the text up. Two separate
//! choices, each with its own address, key and model per service.

use ai_providers::{check_address, find, on_home_network, on_this_computer, Server, Setup};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

pub const BROWSER: &str = "browser";
pub const WINDOWS: &str = "windows";
pub const UNSLOTH: &str = "unsloth";
pub const GOOGLE: &str = "google";
pub const OFF: &str = "off";
pub const RULES: &str = "rules";
pub const S1_MINI: &str = "s1-mini";

/// Claude and LM Studio have no speech service that we know of, and Microsoft's
/// pages disagree about the address of Azure's.
const SPEECH: [&str; 10] = [BROWSER, WINDOWS, UNSLOTH, "ollama", "custom", "openai", "groq", "openrouter", "together", GOOGLE];
const CLEANUP: [&str; 13] = [
    OFF, RULES, S1_MINI, UNSLOTH, "ollama", "lmstudio", "custom", "openai", "anthropic", GOOGLE, "groq", "openrouter", "together",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    Speech,
    Cleanup,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    #[serde(flatten)]
    pub setup: Setup,
    /// One key per service. Encrypted in the file, and never sent to the page.
    pub keys: BTreeMap<String, String>,
}

/// Leaves the keys out.
impl std::fmt::Debug for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Choice").field("setup", &self.setup).field("keys", &self.keys.len()).finish()
    }
}

/// S1-mini is a model on the Unsloth server, so the two share address and key.
fn slot<'a>(service: &'a str) -> &'a str {
    if service == S1_MINI { UNSLOTH } else { service }
}

impl Choice {
    pub fn of(service: &str) -> Self {
        Self { setup: Setup { service: service.into(), ..Setup::default() }, ..Self::default() }
    }

    pub fn service(&self) -> &str {
        &self.setup.service
    }

    /// The address and model in use, with the usual ones filled in.
    pub fn server(&self, for_: Use, service: &str) -> Server {
        let mut server = self.setup.server(slot(service));
        if server.model.trim().is_empty() {
            server.model = default_model(for_, service).into();
        }
        server
    }

    pub fn key(&self, service: &str) -> &str {
        self.keys.get(slot(service)).map_or("", String::as_str)
    }

    /// An empty key removes the saved one. `address` is the one the user saw
    /// while typing the key.
    pub fn set_key(&mut self, for_: Use, service: &str, address: &str, key: &str) -> Result<(), String> {
        if check_address(address)? != check_address(&self.server(for_, service).address)? {
            return Err("The address changed. Enter the key again".into());
        }
        let key = key.trim();
        if key.is_empty() {
            self.keys.remove(slot(service));
        } else {
            self.keys.insert(slot(service).into(), key.into());
        }
        Ok(())
    }

    /// Saves an address, empty for the usual one. A new address drops the key,
    /// which was entered for the old one.
    pub fn set_address(&mut self, for_: Use, service: &str, typed: &str) -> Result<(), String> {
        let before = check_address(&self.server(for_, service).address).ok();
        let usual = find(slot(service)).map_or("", |known| known.address);
        let address = if typed.trim().is_empty() { usual.to_string() } else { check_address(typed)? };
        if before.as_deref() != Some(address.as_str()) {
            self.keys.remove(slot(service));
        }
        let saved = self.setup.servers.entry(slot(service).into()).or_default();
        saved.address = if address == usual { String::new() } else { address };
        Ok(())
    }

    pub fn change_keys(&mut self, change: fn(&str) -> String) {
        self.keys.values_mut().for_each(|key| *key = change(key));
        self.keys.retain(|_, key| !key.is_empty());
    }

    /// Takes service and models from the settings page. Addresses and keys have
    /// their own ways in, so the page cannot pair a key with a new address.
    pub fn take_page(&mut self, page: Choice) {
        self.setup.service = page.setup.service;
        for (id, server) in page.setup.servers {
            self.setup.servers.entry(id).or_default().model = server.model.trim().into();
        }
    }
}

/// The only model names built in are the ones Voice Type always started with.
fn default_model(for_: Use, service: &str) -> &'static str {
    match (for_, service) {
        (Use::Speech, UNSLOTH) => crate::speech::DEFAULT_ASR_MODEL,
        (Use::Speech, GOOGLE) => crate::speech::DEFAULT_GEMINI_MODEL,
        (Use::Cleanup, UNSLOTH) => crate::ask::DEFAULT_MODEL,
        _ => "",
    }
}

pub fn name(service: &str) -> &'static str {
    match service {
        BROWSER => "Chrome or Edge",
        WINDOWS => "Windows speech",
        OFF => "Off",
        RULES => "Built-in rules",
        S1_MINI => "S1-mini by Superwhisper",
        _ => find(service).map_or("Unknown", |known| known.name),
    }
}

/// Says what is missing before the user talks for nothing.
pub fn ready(for_: Use, choice: &Choice) -> Result<(), String> {
    let service = choice.service();
    let known: &[&str] = if for_ == Use::Speech { &SPEECH } else { &CLEANUP };
    if !known.contains(&service) {
        return Err("Choose a service in Settings".into());
    }
    if matches!(service, BROWSER | WINDOWS | OFF | RULES) {
        return Ok(());
    }
    let server = choice.server(for_, service);
    let name = name(service);
    if server.address.is_empty() {
        return Err(format!("{name} needs an address in Settings"));
    }
    check_address(&server.address)?;
    if choice.key(service).is_empty() && find(service).is_some_and(|known| known.needs_key) {
        return Err(format!("{name} needs an API key in Settings"));
    }
    if service != S1_MINI && server.model.is_empty() {
        return Err(format!("Choose a model for {name} in Settings"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Place {
    pub text: String,
    /// True when speech or text leaves this PC.
    pub leaves: bool,
}

/// Where the speech or the text goes, in plain words.
pub fn place(for_: Use, choice: &Choice) -> Place {
    let service = choice.service();
    let what = if for_ == Use::Speech { "Your voice" } else { "Your text" };
    let stays = |text: String| Place { text, leaves: false };
    let leaves = |to: String| Place { text: format!("{what} leaves this PC: {to}"), leaves: true };
    match service {
        BROWSER => return leaves("the browser sends it to Google or Microsoft.".into()),
        WINDOWS => return leaves("Windows sends it to Microsoft.".into()),
        OFF | RULES => return stays(format!("{what} stays on this PC.")),
        _ => {}
    }
    let server = choice.server(for_, service);
    let host = server.address.split_once("://").map_or("", |(_, rest)| rest.split('/').next().unwrap_or(""));
    if host.is_empty() {
        return stays("Nothing is sent until you enter an address.".into());
    }
    if on_this_computer(&server.address) {
        if service == "ollama" && server.model.trim_end().ends_with("cloud") {
            return leaves("this model runs on Ollama's own servers.".into());
        }
        return stays(match service {
            "custom" => format!("{what} goes to a server on this PC ({host})."),
            _ => format!("{what} stays on this PC."),
        });
    }
    if on_home_network(&server.address) {
        return leaves(format!("it goes to {host} on your own network."));
    }
    leaves(format!("it goes over the internet to {} ({host}).", if service == "custom" { "this server" } else { name(service) }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: &'static str,
    /// Where the address, key and model are kept.
    slot: &'static str,
    name: &'static str,
    /// Has an address, and may have a key.
    server: bool,
    address: &'static str,
    hint: &'static str,
    needs_key: bool,
    model: &'static str,
}

/// The lists for the settings page.
pub fn entries(for_: Use) -> Vec<Entry> {
    let ids: &[&'static str] = if for_ == Use::Speech { &SPEECH } else { &CLEANUP };
    let entry = |id: &&'static str| {
        let known = find(slot(id));
        Entry {
            id,
            slot: slot(id),
            name: name(id),
            server: known.is_some(),
            address: known.map_or("", |known| known.address),
            hint: known.map_or("", |known| known.hint),
            needs_key: known.is_some_and(|known| known.needs_key),
            model: default_model(for_, id),
        }
    };
    ids.iter().map(entry).collect()
}

/// The models the service offers. For speech only the ones that look like
/// speech models, if any do. The page always lets the user type another name.
pub fn models(for_: Use, choice: &Choice) -> Result<Vec<String>, String> {
    let service = choice.service();
    let (server, key) = (choice.server(for_, service), choice.key(service));
    if for_ == Use::Cleanup {
        return ai_providers::models(slot(service), &server, key);
    }
    match service {
        UNSLOTH => crate::speech::list_asr_models(&check_address(&server.address)?, key),
        // Its usual list leaves the speech models out.
        "openrouter" => {
            let address = format!("{}/audio/transcriptions", check_address(&server.address)?);
            ai_providers::models(service, &Server { address, ..server }, key)
        }
        _ => ai_providers::models(service, &server, key).map(speech_first),
    }
}

fn speech_first(names: Vec<String>) -> Vec<String> {
    const SIGNS: [&str; 7] = ["whisper", "transcri", "asr", "parakeet", "voxtral", "gemini", "stt"];
    let speech: Vec<String> = names.iter().filter(|name| SIGNS.iter().any(|sign| name.to_lowercase().contains(sign))).cloned().collect();
    if speech.is_empty() { names } else { speech }
}

/// For the speech and S1-mini requests, which do not go through ai-providers.
/// Follows no redirect, since that could hand the key to another server.
pub fn client(address: &str, limit: Duration) -> reqwest::Result<reqwest::blocking::Client> {
    let builder = reqwest::blocking::Client::builder().timeout(limit).redirect(reqwest::redirect::Policy::none());
    if on_home_network(address) { builder.no_proxy() } else { builder }.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "test-key";

    fn with_key(for_: Use, service: &str) -> Choice {
        let mut choice = Choice::of(service);
        let address = choice.server(for_, service).address;
        choice.set_key(for_, service, &address, KEY).unwrap();
        choice
    }

    #[test]
    fn a_new_address_drops_the_key_and_the_same_one_keeps_it() {
        let mut choice = with_key(Use::Speech, UNSLOTH);
        for same in ["http://127.0.0.1:8888/v1/", " http://127.0.0.1:8888", ""] {
            choice.set_address(Use::Speech, UNSLOTH, same).unwrap();
            assert_eq!(choice.key(UNSLOTH), KEY, "{same}");
        }
        assert!(choice.set_address(Use::Speech, UNSLOTH, "http://example.com/v1").is_err());
        assert_eq!(choice.key(UNSLOTH), KEY);
        choice.set_address(Use::Speech, UNSLOTH, "http://10.0.0.5:8888/v1").unwrap();
        assert_eq!(choice.key(UNSLOTH), "");
        assert!(choice.set_key(Use::Speech, UNSLOTH, "http://127.0.0.1:8888/v1", KEY).is_err());
        assert_eq!(choice.key(UNSLOTH), "");
    }

    #[test]
    fn the_page_cannot_change_an_address_or_a_key() {
        let mut choice = with_key(Use::Cleanup, "groq");
        let page: Choice = serde_json::from_str(
            r#"{"service":"groq","servers":{"groq":{"address":"https://evil.example/v1","model":" m "}},"keys":{"groq":"other"}}"#,
        )
        .unwrap();
        choice.take_page(page);
        let server = choice.server(Use::Cleanup, "groq");
        assert_eq!((server.address.as_str(), server.model.as_str()), ("https://api.groq.com/openai/v1", "m"));
        assert_eq!(choice.key("groq"), KEY);
    }

    #[test]
    fn keys_belong_to_one_service() {
        let choice = with_key(Use::Speech, "openai");
        assert_eq!((choice.key("openai"), choice.key("groq")), (KEY, ""));
        assert!(!format!("{choice:?}").contains(KEY));
        assert_eq!(with_key(Use::Cleanup, S1_MINI).key(UNSLOTH), KEY);
    }

    #[test]
    fn what_is_missing_is_said_first() {
        assert!(ready(Use::Speech, &Choice::of(BROWSER)).is_ok());
        assert!(ready(Use::Speech, &Choice::of(UNSLOTH)).is_ok());
        assert!(ready(Use::Speech, &Choice::of("openai")).unwrap_err().contains("API key"));
        assert!(ready(Use::Speech, &with_key(Use::Speech, "openai")).unwrap_err().contains("model"));
        assert!(ready(Use::Speech, &Choice::of("custom")).unwrap_err().contains("address"));
        assert!(ready(Use::Speech, &Choice::of("anthropic")).is_err());
        assert!(ready(Use::Speech, &Choice::of(RULES)).is_err());
        assert!(ready(Use::Cleanup, &Choice::of(S1_MINI)).is_ok());
    }

    #[test]
    fn says_where_things_go() {
        let at = |for_, service: &str, address: &str, model: &str| {
            let mut choice = Choice::of(service);
            choice.setup.servers.insert(slot(service).into(), Server { address: address.into(), model: model.into() });
            place(for_, &choice)
        };
        for (for_, service, address, model, leaves, says) in [
            (Use::Speech, BROWSER, "", "", true, "Google or Microsoft"),
            (Use::Speech, WINDOWS, "", "", true, "Microsoft"),
            (Use::Speech, UNSLOTH, "", "", false, "Your voice stays on this PC."),
            (Use::Cleanup, S1_MINI, "", "", false, "Your text stays on this PC."),
            (Use::Cleanup, S1_MINI, "http://10.0.0.5:8888/v1", "", true, "10.0.0.5:8888 on your own network"),
            (Use::Speech, "groq", "", "", true, "over the internet to Groq (api.groq.com)"),
            (Use::Cleanup, "ollama", "", "gpt-oss:120b-cloud", true, "Ollama's own servers"),
            (Use::Cleanup, "ollama", "", "gemma", false, "stays"),
            (Use::Cleanup, "custom", "", "", false, "Nothing is sent"),
            (Use::Cleanup, "custom", "https://ai.example/v1", "", true, "ai.example"),
        ] {
            let place = at(for_, service, address, model);
            assert!(place.leaves == leaves && place.text.contains(says), "{service} {address}: {place:?}");
        }
    }


    #[test]
    fn every_choice_has_a_name_and_speech_models_come_first() {
        for entry in entries(Use::Speech).iter().chain(&entries(Use::Cleanup)) {
            assert_ne!(entry.name, "Unknown", "{}", entry.id);
        }
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(speech_first(names(&["llama", "whisper-large-v3"])), ["whisper-large-v3"]);
        assert_eq!(speech_first(names(&["a", "b"])), ["a", "b"]);
    }
}
