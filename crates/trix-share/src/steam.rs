//! What Trix asks Steam: what is the app with this number? There is nothing about the
//! user in that, and it takes no account.

use std::io::Read as _;

use serde_json::{Value, json};
use trix_core::steam::{App, Kind, kind};
use ureq::Agent;

use crate::web;

/// What Steam's own store asks, open to everybody.
const STEAM: &str = "https://api.steampowered.com";

/// Where the pictures in the store are.
const PICTURES: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";

/// The longest address of a picture that Discord takes.
const LONGEST_ADDRESS: usize = 256;

const WHO: &str = concat!("trix/", env!("CARGO_PKG_VERSION"));

pub struct Steam {
    agent: Agent,
    base: String,
}

impl Default for Steam {
    fn default() -> Self {
        Self::new()
    }
}

impl Steam {
    pub fn new() -> Self {
        Self::at(STEAM)
    }

    /// For the tests, whose Steam is on this computer.
    pub fn at(base: &str) -> Self {
        Self { agent: web::agent(base, WHO), base: base.to_string() }
    }

    /// What has this number. `None` if it is not in the store. An error says why there
    /// was no answer, for the log.
    pub fn ask(&self, number: u32) -> Result<Option<App>, String> {
        let question = json!({
            "ids": [{ "appid": number }],
            // Steam insists on a country. It is this one for everybody, wherever they are.
            "context": { "country_code": "US" },
            "data_request": { "include_assets": true },
        });
        let mut answer = self
            .agent
            .get(format!("{}/IStoreBrowseService/GetItems/v1/", self.base))
            .query("input_json", question.to_string())
            .config()
            .timeout_global(Some(web::ANSWER))
            .build()
            .call()
            .map_err(|error| error.to_string())?;
        if answer.status() != 200 {
            return Err(format!("it said {}", answer.status()));
        }
        let mut text = Vec::new();
        let body = answer.body_mut().as_reader();
        body.take(web::LONGEST_ANSWER).read_to_end(&mut text).map_err(|error| error.to_string())?;
        let answer: Value = serde_json::from_slice(&text).map_err(|error| error.to_string())?;
        let item = answer.pointer("/response/store_items/0").ok_or("there is nothing in it")?;
        Ok(app(item, number))
    }
}

/// What Steam says about one number, if it has it in its store.
fn app(item: &Value, number: u32) -> Option<App> {
    let value = |key: &str| item.get(key).and_then(Value::as_u64);
    if value("success") != Some(1) || value("appid") != Some(number.into()) {
        return None;
    }
    let kind = kind(value("type")?);
    let picture = item.get("assets").filter(|_| kind == Kind::Game).and_then(picture);
    Some(App { number, kind, picture })
}

/// The address of the picture that Steam's library shows a game with, or else of the one
/// on its page in the store.
fn picture(assets: &Value) -> Option<String> {
    let text = |key: &str| assets.get(key).and_then(Value::as_str);
    let (before, after) = text("asset_url_format")?.split_once("${FILENAME}")?;
    let file = text("library_capsule").or_else(|| text("header"))?;
    let address = format!("{PICTURES}{before}{file}{after}");
    // Discord refuses a card with any other, and all of the card with it.
    let is_one = address.len() <= LONGEST_ADDRESS && address.bytes().all(|b| b.is_ascii_graphic());
    is_one.then_some(address)
}
