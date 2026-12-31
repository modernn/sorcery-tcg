//! A minion that heals itself whenever it survives damage. Every fixture is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::session::{Session, StepResult};

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn minion(extra: &Value) -> Value {
    with(
        json!({"cardType":"minion","attack":1,"defense":5,"manaCost":0,"summonToAnySite":true,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

fn magic(effects: &Value) -> Value {
    json!({"cardType":"magic","manaCost":0,"effectProgram":{"effects":effects},
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn manifest(cards: &Value, north: &[&str], south: &[&str]) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let all = with(
        json!({"avatar":avatar,"site":{"cardType":"site","elements":["earth"]}}),
        &cards
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, card)| {
                ["avatar", "site"].contains(&id.as_str())
                    || card["token"] == true
                    || north.contains(&id.as_str())
                    || south.contains(&id.as_str())
            })
            .map(|(id, card)| (id.clone(), card.clone()))
            .collect(),
    );
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":7,
        "authority":{"mode":"synthetic","revisionId":"synthetic-survive-damage-v1",
            "contentHash":identity_hash(&json!({"fixture":"survive-damage"})).unwrap()},
        "cards":all,
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":north},
            "south":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":south}
        }
    });
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Receipt {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .expect("expected engine-issued action");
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
    receipt
}

/// Saves and restores, so that every later step also proves the restored pause.
fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    let actions = session.legal_actions().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert_eq!(actions, session.legal_actions().unwrap());
    assert!(session.verify_replay().unwrap());
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn play_site(session: &mut Session, cell: &str) {
    if state(session)["phase"] == "draw" {
        act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    }
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

fn end_turn(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "end-turn")
}

fn summon(session: &mut Session, card: &str, cell: &str) -> String {
    let receipt = act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    });
    receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-summoned")
        .expect("summoned")
        .payload["instanceId"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// North holds C4 and C3, South C1 and C2, and the listed South minions stand where told.
/// It is North's third turn and the next site is still to be played.
fn board(cards: &Value, north: &[&str], foes: &[(&str, &str)]) -> (Session, Vec<String>) {
    let mut south: Vec<_> = foes.iter().map(|(card, _)| *card).collect();
    south.resize(3, "plain");
    let cards = with(json!({"plain":minion(&json!({}))}), cards);
    let mut session = Session::new(&manifest(&cards, north, &south)).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    for cell in ["C4", "C1", "C3"] {
        play_site(&mut session, cell);
        end_turn(&mut session);
    }
    play_site(&mut session, "C2");
    let ids = foes
        .iter()
        .map(|(card, cell)| summon(&mut session, card, cell))
        .collect();
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    (session, ids)
}

fn unit(session: &Session, id: &str) -> Value {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn hydra(extra: &Value) -> Value {
    with(
        minion(&with(json!({"attack":6,"defense":6}), extra)),
        &json!({"afterSurvivingDamageProgram":{"effects":[
            {"op":"heal-units","recipients":"source","amount":{"damage":"recipient"}}]}}),
    )
}

/// Damages every minion once for each listed amount.
fn hits(amounts: &[u8]) -> Value {
    let effects: Vec<_> = amounts
        .iter()
        .map(|amount| {
            json!({"op":"damage","amount":amount,
                "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}})
        })
        .collect();
    magic(&json!(effects))
}

fn count(receipt: &Receipt, kind: &str) -> usize {
    receipt
        .events
        .iter()
        .filter(|event| event.event_type == kind)
        .count()
}

fn cast(session: &mut Session, card: &str) -> Receipt {
    let receipt = act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    });
    checkpoint(session);
    receipt
}

/// The hydra after one Magic that deals `amounts`, and how often it healed.
fn after_hits(extra: &Value, amounts: &[u8]) -> (Value, usize) {
    let cards = json!({"hydra":hydra(extra),"hits":hits(amounts)});
    let (mut session, _) = board(&cards, &["hydra", "hits", "hits"], &[]);
    let hydra = summon(&mut session, "hydra", "C3");
    let receipt = cast(&mut session, "hits");
    (unit(&session, &hydra), count(&receipt, "minion-healed"))
}

#[test]
fn it_heals_after_every_separate_group_it_survives() {
    let (hydra, heals) = after_hits(&json!({}), &[5]);
    assert_eq!((&hydra["damage"], heals), (&json!(0), 1));
    let (hydra, heals) = after_hits(&json!({}), &[3, 3, 5]);
    assert_eq!((&hydra["damage"], heals), (&json!(0), 3));
}

#[test]
fn enough_at_once_kills_it_and_ward_leaves_nothing_to_heal() {
    let (hydra, heals) = after_hits(&json!({}), &[6]);
    assert!(hydra.is_null());
    assert_eq!(heals, 0);
    let (hydra, heals) = after_hits(&json!({"ward":true}), &[3]);
    assert_eq!((&hydra["damage"], heals), (&json!(0), 0));
}

#[test]
fn lethal_damage_kills_it() {
    let bite = with(
        minion(&json!({"lethal":true})),
        &json!({"genesisProgram":{"effects":[{"op":"damage","amount":1,
            "recipients":{"query":{"area":"source","kind":"minion","excludeSource":true}}}]}}),
    );
    let cards = json!({"hydra":hydra(&json!({})),"viper":bite});
    let (mut session, foes) = board(&cards, &["viper"; 3], &[("hydra", "C3")]);
    let receipt = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "viper" && d["cell"] == "C3"
    });
    assert!(unit(&session, &foes[0]).is_null());
    assert_eq!(count(&receipt, "minion-healed"), 0);
}

#[test]
fn a_silenced_one_keeps_its_damage_also_from_later_groups() {
    let hush = json!({"cardType":"magic","manaCost":0,
        "silenceAndTapNearbyMinionThenMayDrawSpell":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    let cards = json!({"hydra":hydra(&json!({})),"hush":hush,"hits":hits(&[2, 2])});
    let (mut session, foes) = board(
        &cards,
        &["hush", "hits", "hits", "hits", "hits"],
        &[("hydra", "C3")],
    );
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "hush" && d["target"]["instanceId"] == *foes[0]
    });
    while state(&session)["phase"] != "main" {
        act(&mut session, |_| true);
    }
    let receipt = cast(&mut session, "hits");
    assert_eq!(unit(&session, &foes[0])["damage"], 4);
    assert_eq!(count(&receipt, "minion-healed"), 0);
}

/// The hydra attacks one South minion at C2 that `joining` others defend.
fn fight(joining: usize, joiner: &Value) -> (Value, usize) {
    let foe = minion(&json!({"attack":3,"defense":9}));
    let cards = json!({"hydra":hydra(&json!({"charge":true})),"foe":foe,"joiner":with(foe.clone(), joiner)});
    let mut foes = vec![("foe", "C2")];
    foes.resize(joining + 1, ("joiner", "C2"));
    let (mut session, foes) = board(&cards, &["hydra"; 3], &foes);
    let hydra = summon(&mut session, "hydra", "C3");
    act(&mut session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *hydra && d["to"]["cell"] == "C2"
    });
    act(&mut session, |d| {
        d["kind"] == "declare-attack" && d["target"]["instanceId"] == *foes[0]
    });
    for foe in &foes[1..] {
        act(&mut session, |d| {
            d["kind"] == "defend" && d["unitInstanceId"] == **foe
        });
    }
    act(&mut session, |d| {
        d["kind"] == "close-defend" && d["originalTargetParticipates"] == true
    });
    while state(&session)["phase"] == "allocate" {
        checkpoint(&mut session);
        act(&mut session, |d| d["kind"] == "allocate-strike");
    }
    checkpoint(&mut session);
    let heals = session
        .transcript()
        .iter()
        .map(|receipt| count(receipt, "minion-healed"))
        .sum();
    (unit(&session, &hydra), heals)
}

#[test]
fn simultaneous_strikes_add_up_but_first_strikes_come_before() {
    let (hydra, heals) = fight(0, &json!({}));
    assert_eq!((&hydra["damage"], heals), (&json!(0), 1));
    let (hydra, heals) = fight(1, &json!({}));
    assert!(hydra.is_null(), "3 + 3 at once");
    assert_eq!(heals, 0);
    let (hydra, heals) = fight(1, &json!({"strikesFirstWhileDefending":true}));
    assert_eq!((&hydra["damage"], heals), (&json!(0), 2));
}

/// The healer was still switched off when the group hurt it, whichever of the two is hurt first.
#[test]
fn a_neighbour_the_same_damage_wakes_does_not_switch_it_on_in_time() {
    let healer = hydra(&json!({"disabledUnlessAdjacentAlliedSpellcaster":true}));
    let sleeper = minion(&json!({"spellcaster":true,"genesisDisableSelfUntilDamaged":true}));
    let cards = json!({"healer":healer,"sleeper":sleeper,"hits":hits(&[1]),"twice":hits(&[1, 1])});
    // Units are hurt in the order of their identities, which follow from the deck order.
    let mut healer_was_first = std::collections::BTreeSet::new();
    for deck in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for (spell, damage) in [("hits", 1), ("twice", 0)] {
            let deck = deck.map(|index| ["healer", "sleeper", spell][index]);
            let (mut session, _) = board(&cards, &deck, &[]);
            let healer = summon(&mut session, "healer", "C2");
            let sleeper = summon(&mut session, "sleeper", "C2");
            assert_eq!(unit(&session, &sleeper)["disabledUntilDamaged"], true);
            let receipt = cast(&mut session, spell);
            assert_eq!(count(&receipt, "minion-awakened"), 1);
            // By the second group it is awake and heals the damage of both.
            assert_eq!(unit(&session, &healer)["damage"], damage, "{deck:?}");
            let first = receipt
                .events
                .iter()
                .find(|event| event.event_type == "damage-dealt")
                .unwrap();
            healer_was_first.insert(first.payload["instanceId"] == *healer);
        }
    }
    assert_eq!(healer_was_first.len(), 2, "both orders are covered");
}

#[test]
fn one_that_dies_with_the_site_it_was_under_does_not_heal_first() {
    let crater = json!({"cardType":"magic","manaCost":0,"destroyTargetSite":true,
        "discardSiteAsAdditionalCost":true,
        "damageUnitsAboveAndBelowTargetSiteByManhattanDistance":[1, 1, 1, 1, 1],
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    let cards = json!({"hydra":hydra(&json!({"submerge":true})),"crater":crater,
        "site":{"cardType":"site","elements":["water"]}});
    let (mut session, _) = board(&cards, &["hydra", "hydra", "crater"], &[]);
    let mut enter = |cell: &str| {
        act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cell"] == cell && d["region"] == "underwater"
        })
    };
    enter("C2");
    enter("C3");
    let receipt = act(&mut session, |d| {
        d["kind"] == "cast-magic" && d.to_string().contains("\"C2\"")
    });
    checkpoint(&mut session);
    assert_eq!(count(&receipt, "minion-died"), 1);
    // The other one keeps its site, and heals.
    assert_eq!(count(&receipt, "minion-healed"), 1);
    let units = state(&session)["realm"]["units"].clone();
    assert_eq!(units.as_array().unwrap().len(), 1);
    assert_eq!(
        (&units[0]["location"], &units[0]["damage"]),
        (&json!("C3"), &json!(0))
    );
}

#[test]
fn only_a_minion_can_activate_a_heal_of_all_its_damage() {
    let program = |amount: Value| {
        json!({"cost":[{"cost":"tap"}],"program":{"effects":[
            {"op":"heal-units","recipients":"source","amount":amount}]}})
    };
    let avatar = |amount: Value| {
        json!({"avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
            "activatedProgram":program(amount)},"plain":minion(&json!({}))})
    };
    let loads =
        |cards: &Value| Session::new(&manifest(cards, &["plain"; 3], &["plain"; 3])).is_ok();
    assert!(loads(&avatar(json!(3))));
    assert!(loads(&avatar(json!({"bodyOfWater":"recipient"}))));
    assert!(!loads(&avatar(json!({"damage":"recipient"}))));
    assert!(loads(&json!({"plain":minion(
        &json!({"activatedProgram":program(json!({"damage":"recipient"}))})
    )})));
}

#[test]
fn any_other_program_at_that_moment_is_rejected_at_load() {
    let load = |card: Value| {
        Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3])).is_ok()
    };
    assert!(load(hydra(&json!({}))));
    let heal = |recipients: Value, amount: Value| json!({"op":"heal-units","recipients":recipients,"amount":amount});
    let own = heal(json!("source"), json!({"damage":"recipient"}));
    let everyone = json!({"query":{"area":{"realm":{}}}});
    for program in [
        json!({"effects":[]}),
        json!({"effects":[own, own]}),
        json!({"effects":[heal(json!("source"), json!(99))]}),
        json!({"effects":[heal(json!("source"), json!({"damage":"source"}))]}),
        json!({"effects":[heal(json!("source"), json!({"damage":"recipient","plus":1}))]}),
        json!({"effects":[{"op":"draw","zone":"atlas","count":1}]}),
        json!({"effects":[own],"optionalSelection":true}),
    ] {
        assert!(
            !load(minion(&json!({"afterSurvivingDamageProgram":program}))),
            "{program}"
        );
    }
    // All of its damage is a number only a minion has, and only a unit can name itself.
    assert!(!load(magic(&json!([heal(
        everyone,
        json!({"damage":"recipient"})
    )]))));
    assert!(!load(magic(&json!([own]))));
    assert!(load(minion(&json!({"genesisProgram":{"effects":[own]}}))));
}
