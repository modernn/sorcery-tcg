//! A site's Genesis program: it targets a nearby site and damages the minions atop it.
//! Every fixture definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::game::Game;
use sorcery_engine::session::{Session, StepResult};

type Events = Vec<(String, Value)>;

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn minion(extra: &Value) -> Value {
    with(
        json!({"cardType":"minion","attack":1,"defense":3,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},"summonToAnySite":true}),
        extra,
    )
}

fn spell(kind: &str, extra: &Value) -> Value {
    with(
        json!({"cardType":kind,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

fn program() -> Value {
    json!({"selection":{"kind":"site","relation":"nearby"},
        "effects":[{"op":"damage","amount":1,
            "recipients":{"query":{"area":"location","kind":"minion"}}}]})
}

fn desert() -> Value {
    json!({"cardType":"site","elements":["fire"],"genesisProgram":program()})
}

fn manifest(seed: u32, cards: &[(&str, Value)], north: &[&str], south: &[&str]) -> String {
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-site-genesis-v1",
            "contentHash":identity_hash(&json!({"fixture":"site-genesis"})).unwrap()},
        "cards":{
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "site":{"cardType":"site","elements":["earth"]},
            "desert":desert(),
            "plain":minion(&json!({}))},
        "decks":{
            "north":{"avatar":"avatar","spellbook":north,
                "atlas":["site","desert","site","desert","site","desert","site","desert"]},
            "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":south}}});
    for (id, facts) in cards {
        value["cards"][*id] = facts.clone();
    }
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

/// Runs `play` on the first seed whose shuffles allow every step of it.
fn scenario(
    cards: &[(&str, Value)],
    north: &[&str],
    south: &[&str],
    play: impl Fn(&mut Session) -> Option<()>,
) {
    (1..800)
        .find_map(|seed| {
            let mut session = Session::new(&manifest(seed, cards, north, south)).unwrap();
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                })?;
            }
            play(&mut session)
        })
        .expect("a seed that deals the scenario");
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Option<(Value, Events)> {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))?;
    let StepResult::Accepted(receipt) = session
        .step(ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        })
        .unwrap()
    else {
        panic!("issued action rejected");
    };
    let events = receipt
        .events
        .iter()
        .map(|event| (event.event_type.clone(), event.payload.clone()))
        .collect();
    Some((action.descriptor, events))
}

fn play_site(session: &mut Session, card: &str, cell: &str) -> Option<(Value, Events)> {
    act(session, |d| {
        d["kind"] == "play-site" && d["cardId"] == card && d["cell"] == cell
    })
}

fn summon(session: &mut Session, card: &str, cell: &str, region: Option<&str>) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "summon-minion"
            && d["cardId"] == card
            && d["cell"] == cell
            && d["region"].as_str() == region
    })
    .map(|(descriptor, _)| descriptor["cardInstanceId"].clone())
}

/// Ends the turn and draws a site for the next player.
fn pass(session: &mut Session, zone: &str) -> Option<()> {
    act(session, |d| d["kind"] == "end-turn")?;
    act(session, |d| d["kind"] == "draw" && d["zone"] == zone)?;
    Some(())
}

fn targets(session: &Session) -> Vec<String> {
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability-location");
            assert_eq!(action.descriptor["location"]["region"], "surface");
            action.descriptor["location"]["cell"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    cells.sort();
    cells
}

fn target(session: &mut Session, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-location" && d["location"]["cell"] == cell
    })
    .map(|(_, events)| events)
}

fn unit(session: &Session, id: &Value) -> Option<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .cloned()
}

fn has(events: &Events, kind: &str) -> bool {
    events.iter().any(|(event, _)| event == kind)
}

fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

#[test]
fn damages_every_minion_atop_the_target_site_and_nothing_else() {
    scenario(
        &[
            ("flyer", minion(&json!({"airborne":true}))),
            ("digger", minion(&json!({"burrowing":true}))),
            (
                "frail",
                minion(&json!({"defense":1,
                "deathriteProgram":{"effects":[{"op":"draw-card"}]}})),
            ),
        ],
        &["flyer", "digger", "plain"],
        &["frail", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            let flyer = summon(session, "flyer", "C4", None)?;
            let digger = summon(session, "digger", "C4", Some("underground"))?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            let frail = summon(session, "frail", "C4", None)?;
            pass(session, "atlas")?;
            let (_, events) = play_site(session, "desert", "C3")?;
            assert!(!has(&events, "genesis-damage-allocated"));
            let away = {
                assert_eq!(state(session)["phase"], "ability-choice");
                assert_eq!(state(session)["decisionSeat"], "north");
                // Both sites within one square, itself included; never an empty square.
                assert_eq!(targets(session), ["C3", "C4"]);
                checkpoint(session);
                unit(session, &digger)?
            };
            let events = target(session, "C4")?;
            let mut hit: Vec<_> = events
                .iter()
                .filter(|(kind, _)| kind == "genesis-damage-allocated")
                .map(|(_, payload)| {
                    assert_eq!(payload["amount"], 1);
                    payload["targetInstanceId"].to_string()
                })
                .collect();
            hit.sort();
            let mut expected = [flyer.to_string(), frail.to_string()];
            expected.sort();
            assert_eq!(hit, expected);
            assert_eq!(unit(session, &digger)?, away);
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 20);
            // The Deathrite pauses for its choice; the turn then goes on.
            assert_eq!(state(session)["decisionSeat"], "south");
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
            })?;
            assert!(unit(session, &frail).is_none());
            assert_eq!(unit(session, &flyer)?["damage"], 1);
            assert_eq!(state(session)["phase"], "main");
            assert_eq!(state(session)["decisionSeat"], "north");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn first_site_can_target_only_itself_and_does_nothing_there() {
    scenario(
        &[],
        &["plain", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "desert", "C4")?;
            assert_eq!(targets(session), ["C4"]);
            let events = target(session, "C4")?;
            assert!(!has(&events, "genesis-damage-allocated"));
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_enemy_ward_stops_the_damage_and_your_own_does_not() {
    let bless = || spell("magic", &json!({"wardNearbyMinionOrSite":true}));
    for enemy in [true, false] {
        scenario(
            &[("bless", bless())],
            &["bless", "plain", "plain"],
            &["bless", "plain", "plain"],
            |session| {
                let ward = |session: &mut Session, cell: &str| {
                    act(session, |d| {
                        d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == cell
                    })
                };
                play_site(session, "site", "C4")?;
                let own = summon(session, "plain", "C4", None)?;
                if !enemy {
                    ward(session, "C4")?;
                }
                pass(session, "atlas")?;
                play_site(session, "site", "C1")?;
                pass(session, "atlas")?;
                pass(session, "atlas")?;
                play_site(session, "site", "C2")?;
                let foe = summon(session, "plain", "C2", None)?;
                if enemy {
                    // The south Avatar stands at C1, one square away.
                    ward(session, "C2")?;
                }
                pass(session, "atlas")?;
                play_site(session, "desert", "C3")?;
                assert_eq!(targets(session), ["C2", "C3", "C4"]);
                let events = target(session, if enemy { "C2" } else { "C4" })?;
                assert_eq!(has(&events, "ward-broken"), enemy);
                assert_eq!(has(&events, "genesis-damage-allocated"), !enemy);
                assert_eq!(unit(session, &foe)?["damage"], 0);
                assert_eq!(unit(session, &own)?["damage"], u8::from(!enemy));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_warded_minion_atop_loses_its_ward_instead() {
    scenario(
        &[("holy", minion(&json!({"ward":true})))],
        &["holy", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            let holy = summon(session, "holy", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "desert", "C3")?;
            let events = target(session, "C4")?;
            assert!(has(&events, "ward-broken"));
            assert_eq!(unit(session, &holy)?["damage"], 0);
            assert_eq!(unit(session, &holy)?["warded"], false);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn rubble_is_a_legal_target() {
    scenario(
        &[("wreck", spell("magic", &json!({"destroyTargetSite":true})))],
        &["wreck", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C3")?;
            let atop = summon(session, "plain", "C3", None)?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d.to_string().contains("\"C3\"")
            })?;
            assert!(state(session)["realm"].to_string().contains("rubble"));
            play_site(session, "desert", "D4")?;
            assert_eq!(targets(session), ["C3", "C4", "D4"]);
            target(session, "C3")?;
            assert_eq!(unit(session, &atop)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_that_replaces_rubble_triggers() {
    scenario(
        &[("wreck", spell("magic", &json!({"destroyTargetSite":true})))],
        &["wreck", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C3")?;
            let atop = summon(session, "plain", "C3", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d.to_string().contains("\"C3\"")
            })?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"].as_str().unwrap().contains("site")
                    && d["cardId"] == "desert"
                    && d["cell"] == "C3"
            })?;
            assert_eq!(targets(session), ["C3", "C4"]);
            checkpoint(session);
            target(session, "C3")?;
            assert_eq!(unit(session, &atop)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_silenced_site_does_not_trigger() {
    scenario(
        &[(
            "hush",
            spell(
                "aura",
                &json!({"silenceAffectedSitesAndArtifactsThere":true}),
            ),
        )],
        &["hush", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
            })?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "desert", "C3")?;
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn admission_refuses_what_a_site_source_has_not_settled() {
    let refused = |card: Value, expected: &str| {
        let spells = ["plain", "plain", "plain"];
        let encoded = manifest(1, &[("desert", card)], &spells, &spells);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled site program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut card = desert();
        change(&mut card["genesisProgram"]);
        card
    };
    refused(
        with(desert(), &json!({"genesisGainMana":1})),
        "cannot be mixed with legacy Genesis effects",
    );
    refused(
        changed(&|program| program["selection"] = Value::Null),
        "location requires location selection",
    );
    refused(
        changed(&|program| program["selection"]["kind"] = json!("location")),
        "location selection is unsupported for site Genesis programs",
    );
    refused(
        changed(&|program| {
            *program = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
                "effects":[{"op":"damage","amount":1,"recipients":"target"}]});
        }),
        "requires site selection",
    );
    refused(
        changed(&|program| program["optionalSelection"] = json!(true)),
        "optional site Genesis target declaration is unsupported",
    );
    refused(
        changed(&|program| program["selection"]["extra"] = json!(1)),
        "unknown field",
    );
    refused(
        changed(&|program| program["selection"]["relation"] = json!({"nearby":null})),
        "relation must be",
    );
    let query = "/effects/0/recipients/query";
    for (key, value) in [
        ("area", json!("source")),
        ("kind", Value::Null),
        ("relation", json!("nearby")),
        ("subtype", json!("Undead")),
        ("withoutKeyword", json!("airborne")),
    ] {
        refused(
            changed(&|program| program.pointer_mut(query).unwrap()[key] = value.clone()),
            "genesisProgram",
        );
    }
    refused(
        changed(&|program| program["effects"] = json!([{"op":"draw","zone":"atlas","count":1}])),
        "effects[0] is unsupported for site Genesis programs",
    );

    for field in [
        "genesisProgram",
        "atEndOfControllerTurnProgram",
        "atStartOfControllerTurnProgram",
    ] {
        refused(
            minion(&json!({field: program()})),
            "site selection is unsupported",
        );
    }
}

#[test]
fn an_earth_site_with_a_program_is_refused_beside_an_avatar_that_makes_rubble() {
    let avatar = |extra: &Value| {
        let base = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
        ("avatar", with(base, extra))
    };
    let load = |avatar: (&'static str, Value), element: &str| {
        let mut card = desert();
        card["elements"] = json!([element]);
        let spells = ["plain", "plain", "plain"];
        Game::from_manifest_json(&manifest(1, &[avatar, ("desert", card)], &spells, &spells))
            .err()
            .map(|error| error.to_string())
    };
    let rubble = json!({"earthSitePlayCreatesAdjacentRubble":true});
    assert_eq!(load(avatar(&rubble), "fire"), None);
    assert_eq!(load(avatar(&json!({})), "earth"), None);
    let error = load(avatar(&rubble), "earth").unwrap_or_default();
    assert!(error.contains("create Rubble"), "{error}");
}

#[test]
fn a_site_that_an_avatar_puts_in_place_of_rubble_triggers() {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
        "replaceAdjacentRubbleWithTopAtlasSite":true});
    scenario(
        &[
            ("avatar", avatar),
            ("wreck", spell("magic", &json!({"destroyTargetSite":true}))),
        ],
        &["wreck", "plain", "plain", "plain", "plain"],
        &["plain", "plain", "plain"],
        |session| {
            play_site(session, "site", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "site", "C3")?;
            let atop = summon(session, "plain", "C3", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d.to_string().contains("\"C3\"")
            })?;
            pass(session, "atlas")?;
            pass(session, "spellbook")?;
            let (_, events) = act(session, |d| d["kind"].as_str().unwrap().contains("replace"))?;
            if !events
                .iter()
                .any(|(kind, played)| kind == "site-played" && played["cardId"] == "desert")
            {
                return None;
            }
            checkpoint(session);
            target(session, "C3")?;
            assert_eq!(unit(session, &atop)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}
