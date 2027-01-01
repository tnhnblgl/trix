//! What Trix asks Steam about a game it does not know, and what it makes of the answer.
//! The Steam of these tests is on this computer.

mod our_discord;

use our_discord::{Answer, OurDiscord};
use serde_json::{Value, json};
use trix_core::steam::{App, Kind};
use trix_share::Steam;

const NUMBER: u32 = 4_262_460;

/// What Steam said about ROB RUN on 2027-01-01, without what Trix does not look at.
fn rob_run() -> Value {
    json!({
        "item_type": 0,
        "id": NUMBER,
        "success": 1,
        "visible": true,
        "name": "ROB RUN",
        "appid": NUMBER,
        "type": 0,
        "assets": {
            "asset_url_format": "steam/apps/4262460/${FILENAME}?t=1795595062",
            "header": "db8e0cf43c9475b96fb9446b4908de79fcb9f619/header.jpg",
            "library_capsule": "69a7d94807fcdea67f649ecfa3da0aab369bd767/library_capsule.jpg",
        },
    })
}

/// Asks a Steam that has this to say about the number.
fn asked(item: Value) -> Option<App> {
    let answer = json!({ "response": { "store_items": [item] } });
    Steam::at(&OurDiscord::always(200, &answer.to_string()).base).ask(NUMBER).unwrap()
}

/// What Steam says about it, with other values for some of the keys.
fn with(changes: Value) -> Value {
    let mut item = rob_run();
    for (key, value) in changes.as_object().unwrap() {
        item[key] = value.clone();
    }
    item
}

#[test]
fn a_game_is_shown_with_its_picture() {
    let app = asked(rob_run()).expect("it is in the store");
    let picture = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/4262460/\
                   69a7d94807fcdea67f649ecfa3da0aab369bd767/library_capsule.jpg?t=1795595062";
    assert_eq!(app, App { number: NUMBER, kind: Kind::Game, picture: Some(picture.to_string()) });
    // Whatever else Steam says about it.
    assert_eq!(asked(with(json!({ "content_descriptorids": [1, 2, 3, 4, 5] }))), Some(app));
}

#[test]
fn steam_hears_the_number_and_nothing_else() {
    let answer = json!({ "response": { "store_items": [rob_run()] } });
    let steam = OurDiscord::always(200, &answer.to_string());
    Steam::at(&steam.base).ask(NUMBER).unwrap();
    let asked = steam.only();
    assert_eq!((asked.method.as_str(), asked.body.len()), ("GET", 0));
    let (path, question) = asked.path.split_once("?input_json=").unwrap();
    assert_eq!(path, "/IStoreBrowseService/GetItems/v1/");
    let question = question.replace("%22", "\"").replace("%7B", "{").replace("%7D", "}");
    let question = question.replace("%5B", "[").replace("%5D", "]").replace("%3A", ":");
    let question: Value = serde_json::from_str(&question.replace("%2C", ",")).unwrap();
    assert_eq!(question["ids"], json!([{ "appid": NUMBER }]));
    assert_eq!(question["context"], json!({ "country_code": "US" }), "wherever the user is");
    let who = asked.header("user-agent").unwrap();
    assert!(who.starts_with("trix/"), "{who}");
    let mut told: Vec<_> = asked.headers.iter().map(|(name, _)| name.as_str()).collect();
    told.sort_unstable();
    assert_eq!(told, ["accept", "host", "user-agent"]);
}

#[test]
fn what_is_no_game_has_no_picture() {
    let app = App { number: NUMBER, kind: Kind::NoGame, picture: None };
    assert_eq!(asked(with(json!({ "type": 6 }))), Some(app));
}

#[test]
fn what_the_store_does_not_have_is_nothing() {
    // So it says for a number that nobody has, and for a game that is still a secret.
    assert_eq!(
        asked(json!({ "item_type": 0, "id": NUMBER, "success": 15, "visible": false })),
        None
    );
    assert_eq!(asked(with(json!({ "appid": 730 }))), None, "that is another one");
    assert_eq!(asked(Value::Null), None);
}

#[test]
fn a_game_without_that_picture_has_another_or_none() {
    let header = json!({ "asset_url_format": "steam/apps/1/${FILENAME}", "header": "header.jpg" });
    let picture = |assets: Value| asked(with(json!({ "assets": assets }))).unwrap().picture;
    let place = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1/header.jpg";
    assert_eq!(picture(header).as_deref(), Some(place));
    assert_eq!(picture(json!({})), None);
    // Discord refuses a card with an address that is none, and all of the card with it.
    let odd = json!({ "asset_url_format": "steam/apps/1/${FILENAME}", "header": "a b.jpg" });
    assert_eq!(picture(odd), None);
    let long = json!({ "asset_url_format": "steam/${FILENAME}", "header": "x".repeat(300) });
    assert_eq!(picture(long), None);
}

#[test]
fn no_answer_is_an_error() {
    for (status, text) in [(500, "{}"), (429, ""), (200, "<html>"), (200, r#"{"response":{}}"#)] {
        let steam = OurDiscord::always(status, text);
        assert!(Steam::at(&steam.base).ask(NUMBER).is_err(), "{status} {text}");
        assert_eq!(steam.asked().len(), 1, "it is asked again later, by the recorder");
    }
    let steam = OurDiscord::new(|_, _| Answer::CutAtTheEnd);
    assert!(Steam::at(&steam.base).ask(NUMBER).is_err());
}
