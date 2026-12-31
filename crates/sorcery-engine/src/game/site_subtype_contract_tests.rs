use super::Game;
use crate::facts::{CardFacts, parse_card_definition};
use serde_json::json;

#[test]
fn printed_tower_and_legacy_qualification_have_independent_suppression_contracts() {
    for names in [
        None,
        Some(json!([])),
        Some(json!(["River"])),
        Some(json!(["Tower"])),
    ] {
        for legacy in [false, true] {
            for lost in [false, true] {
                let mut card = json!({"cardType":"site","elements":[]});
                if let Some(names) = &names {
                    card["subtypes"] = names.clone();
                }
                if legacy {
                    card["isTower"] = json!(true);
                }
                let CardFacts::Site(facts) = parse_card_definition("site", &card).unwrap() else {
                    panic!("Site")
                };
                let expected = if names == Some(json!(["Tower"])) {
                    true
                } else if lost {
                    false
                } else {
                    legacy
                };
                assert_eq!(Game::site_qualifies_as_tower(&facts, lost), expected);
            }
        }
    }
}
