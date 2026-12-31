//! A weaker target brought to the source, and a "may" asked on the way. Every fixture is
//! synthetic.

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

fn manifest(cards: &Value, north: &[&str], south: &[&str]) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let all = with(
        json!({"avatar":avatar,"site":{"cardType":"site","elements":["earth"]}}),
        &cards
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, card)| {
                card["token"] == true
                    || north.contains(&id.as_str())
                    || south.contains(&id.as_str())
            })
            .map(|(id, card)| (id.clone(), card.clone()))
            .collect(),
    );
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":7,
        "authority":{"mode":"synthetic","revisionId":"synthetic-teleport-and-may-v1",
            "contentHash":identity_hash(&json!({"fixture":"teleport-and-may"})).unwrap()},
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

/// Each side plays its sites in turn; South's last turn also summons the listed minions. It is
/// then North's turn, with a site still to be played.
fn board(
    cards: &Value,
    north: &[&str],
    (north_cells, south_cells): (&[&str], &[&str]),
    foes: &[(&str, &str)],
) -> (Session, Vec<String>) {
    let mut south: Vec<_> = foes.iter().map(|(card, _)| *card).collect();
    south.resize(3, "plain");
    let cards = with(json!({"plain":minion(&json!({"defense":4}))}), cards);
    let mut session = Session::new(&manifest(&cards, north, &south)).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    let mut ids = Vec::new();
    for (turn, (north_cell, south_cell)) in north_cells.iter().zip(south_cells).enumerate() {
        play_site(&mut session, north_cell);
        end_turn(&mut session);
        play_site(&mut session, south_cell);
        if turn + 1 == south_cells.len() {
            ids = foes
                .iter()
                .map(|(card, cell)| summon(&mut session, card, cell))
                .collect();
        }
        end_turn(&mut session);
    }
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    (session, ids)
}

const SHORT: (&[&str], &[&str]) = (&["C4", "C3"], &["C1", "C2"]);

fn unit(session: &Session, id: &str) -> Value {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn avatar_life(session: &Session, seat: &str) -> Value {
    state(session)["players"][seat]["avatar"]["life"].clone()
}

fn has(receipt: &Receipt, kind: &str) -> bool {
    receipt.events.iter().any(|event| event.event_type == kind)
}

fn program() -> Value {
    json!({"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere",
            "power":"less-than-source"},
        "effects":[
            {"op":"teleport","recipients":"target","destination":"source"},
            {"op":"may","then":1},
            {"op":"strike","striker":"source","recipients":"target"},
            {"op":"heal","who":"controller","amount":1}]})
}

fn harpy(extra: &Value) -> Value {
    with(
        with(minion(&json!({"attack":3,"defense":3})), extra),
        &json!({"genesisProgram":program()}),
    )
}

/// Summons the harpy at C3 and returns its identity with everything that followed.
fn arrive(session: &mut Session) -> (String, Receipt) {
    let receipt = act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "harpy" && d["cell"] == "C3"
    });
    let id = receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-summoned")
        .unwrap()
        .payload["instanceId"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, receipt)
}

fn offered(session: &Session) -> Vec<String> {
    let mut ids: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability");
            action.descriptor["target"]["instanceId"]
                .as_str()
                .expect("a target must be declared")
                .to_owned()
        })
        .collect();
    ids.sort();
    ids
}

fn pick(session: &mut Session, target: &str) -> Receipt {
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == target
    })
}

fn answer(session: &mut Session, accept: bool) -> Receipt {
    let offered: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor)
        .collect();
    assert_eq!(offered.len(), 2, "{offered:?}");
    assert!(offered.iter().all(|d| d["kind"] == "choose-ability-may"));
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == accept
    })
}

#[test]
fn the_target_comes_to_the_source_and_the_strike_is_up_to_the_controller() {
    for accept in [true, false] {
        let cards = json!({"harpy":harpy(&json!({"stealth":true}))});
        let (mut session, foes) = board(&cards, &["harpy"; 3], SHORT, &[("plain", "C1")]);
        let (harpy, _) = arrive(&mut session);
        let receipt = pick(&mut session, &foes[0]);
        assert!(has(&receipt, "unit-teleported"));
        assert!(!has(&receipt, "strike-damage-allocated"));
        assert_eq!(unit(&session, &foes[0])["location"], "C3");
        assert_eq!(state(&session)["decisionSeat"], "north");
        let receipt = answer(&mut session, accept);
        assert_eq!(has(&receipt, "strike-damage-allocated"), accept);
        assert_eq!(
            unit(&session, &foes[0])["damage"],
            if accept { 3 } else { 0 }
        );
        assert_eq!(unit(&session, &harpy)["damage"], 0);
        // Only the strike gives the source away, and the rest happens either way.
        assert_eq!(has(&receipt, "stealth-lost"), accept);
        assert_eq!(state(&session)["phase"], "main");
        assert!(has(&receipt, "avatar-healed") || avatar_life(&session, "north") == 20);
        checkpoint(&mut session);
    }
}

#[test]
fn only_a_minion_with_strictly_less_power_that_can_be_targeted_is_offered() {
    let cards = json!({
        "harpy":harpy(&json!({})),
        // 5 and 0 average to 2, 0 and 6 to 3: attack or defense alone would decide otherwise.
        "glass":minion(&json!({"attack":4,"defense":1})),
        "wall":minion(&json!({"attack":0,"defense":6})),
        "equal":minion(&json!({"attack":3,"defense":3})),
        "hidden":minion(&json!({"stealth":true})),
    });
    let foes = [("glass", "C2"), ("wall", "C2"), ("equal", "C2")];
    let (mut session, ids) = board(&cards, &["harpy"; 3], SHORT, &foes);
    arrive(&mut session);
    assert_eq!(offered(&session), [ids[0].clone()]);
    checkpoint(&mut session);

    // Nobody to declare: the ability is not used and asks nothing.
    let foes = [("equal", "C2"), ("hidden", "C2")];
    let (mut session, _) = board(&cards, &["harpy"; 3], SHORT, &foes);
    let (_, receipt) = arrive(&mut session);
    assert!(!has(&receipt, "unit-teleported"));
    assert_eq!(state(&session)["phase"], "main");
}

#[test]
fn a_target_already_there_stays_and_may_still_be_struck() {
    let cards = json!({"harpy":harpy(&json!({}))});
    let (mut session, foes) = board(&cards, &["harpy"; 3], SHORT, &[("plain", "C3")]);
    arrive(&mut session);
    let receipt = pick(&mut session, &foes[0]);
    assert!(!has(&receipt, "unit-teleported"));
    assert!(has(&answer(&mut session, true), "strike-damage-allocated"));
}

#[test]
fn an_enemy_ward_stops_both_parts_and_nothing_is_asked() {
    let cards =
        json!({"harpy":harpy(&json!({})),"saint":minion(&json!({"ward":true,"defense":4}))});
    let (mut session, foes) = board(&cards, &["harpy"; 3], SHORT, &[("saint", "C2")]);
    arrive(&mut session);
    let receipt = pick(&mut session, &foes[0]);
    assert!(has(&receipt, "ward-broken"));
    assert!(!has(&receipt, "unit-teleported"));
    assert_eq!(unit(&session, &foes[0])["location"], "C2");
    assert_eq!(state(&session)["phase"], "main");
    checkpoint(&mut session);
}

#[test]
fn a_struck_target_dies_before_the_program_goes_on() {
    let martyr = minion(&json!({"defense":1,
        "deathriteProgram":{"effects":[{"op":"draw","zone":"atlas","count":1}]}}));
    let mut harpy = harpy(&json!({}));
    harpy["genesisProgram"]["effects"][3] = json!({"op":"draw","zone":"spellbook","count":1});
    let cards = json!({"harpy":harpy,"martyr":martyr});
    let (mut session, foes) = board(&cards, &["harpy"; 5], SHORT, &[("martyr", "C2")]);
    arrive(&mut session);
    pick(&mut session, &foes[0]);
    let receipt = answer(&mut session, true);
    let at = |kind: &str| {
        receipt
            .events
            .iter()
            .position(|event| event.event_type == kind)
            .unwrap_or_else(|| panic!("no {kind}"))
    };
    assert!(at("minion-died") < at("spell-drawn"));
    assert!(at("site-drawn") < at("spell-drawn"));
    assert!(unit(&session, &foes[0]).is_null());
}

#[test]
fn a_large_target_arrives_where_the_controller_says() {
    let cards = json!({"harpy":harpy(&json!({"attack":6,"defense":6})),
        "whale":minion(&json!({"occupiesSquareArea":2}))});
    let sites: (&[&str], &[&str]) = (&["C4", "C3", "B4", "B3"], &["C1", "C2", "B1", "B2"]);
    for choice in ["B2", "B3"] {
        let (mut session, foes) = board(&cards, &["harpy"; 3], sites, &[("whale", "B1")]);
        arrive(&mut session);
        let receipt = pick(&mut session, &foes[0]);
        assert!(!has(&receipt, "unit-teleported"));
        let mut offered: Vec<_> = session
            .legal_actions()
            .unwrap()
            .into_iter()
            .map(|action| action.descriptor["location"]["cell"].clone())
            .collect();
        offered.sort_by_key(ToString::to_string);
        assert_eq!(offered, ["B2", "B3"]);
        checkpoint(&mut session);
        let receipt = act(&mut session, |d| {
            d["kind"] == "choose-ability-location" && d["location"]["cell"] == choice
        });
        assert!(has(&receipt, "unit-teleported"));
        assert_eq!(unit(&session, &foes[0])["location"], choice);
        answer(&mut session, true);
        assert_eq!(unit(&session, &foes[0]), Value::Null);
    }
}

#[test]
fn admission_refuses_the_steps_where_no_minion_stands_behind_them() {
    let refused = |card: Value, expected: &str| {
        let error = Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3]))
            .expect_err("unsettled program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut card = harpy(&json!({}));
        change(&mut card["genesisProgram"]);
        card
    };
    let magic = |program: Value| {
        json!({"cardType":"magic","manaCost":0,"effectProgram":program,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
    };
    refused(magic(program()), "requires a unit source");
    refused(
        magic(
            json!({"effects":[{"op":"may","then":1},{"op":"heal","who":"controller","amount":1}]}),
        ),
        "may is unsupported for Magic programs",
    );
    refused(
        with(
            minion(&json!({})),
            &json!({"deathriteProgram":{"effects":[{"op":"may","then":1},{"op":"draw-card"}]}}),
        ),
        "",
    );
    refused(
        changed(&|program| program["selection"]["unitKind"] = Value::Null),
        "power requires unitKind minion",
    );
    refused(
        changed(&|program| {
            program["selection"]
                .as_object_mut()
                .unwrap()
                .remove("power");
            program["selection"]["unitKind"] = json!("avatar");
        }),
        "requires a minion target",
    );
    for (key, value) in [
        ("power", json!("less")),
        ("power", Value::Null),
        ("power", json!({"less-than-source":null})),
    ] {
        refused(
            changed(&|program| program["selection"][key] = value.clone()),
            "genesisProgram",
        );
    }
    refused(
        changed(&|program| program["effects"][0]["destination"] = json!("target")),
        "genesisProgram",
    );
    for then in [0, 3] {
        refused(
            changed(&|program| program["effects"][1]["then"] = json!(then)),
            "must cover 1 or more following operations",
        );
    }
    refused(
        changed(&|program| program["effects"][2] = json!({"op":"may","then":1})),
        "cannot guard a choice",
    );
}

#[test]
fn a_strike_for_nothing_is_still_the_controllers_to_make() {
    let cards = json!({"harpy":harpy(&json!({"attack":0,"defense":8,"stealth":true}))});
    let (mut session, foes) = board(&cards, &["harpy"; 3], SHORT, &[("plain", "C2")]);
    arrive(&mut session);
    pick(&mut session, &foes[0]);
    let receipt = answer(&mut session, true);
    assert!(has(&receipt, "stealth-lost"));
    assert_eq!(unit(&session, &foes[0])["damage"], 0);
}

#[test]
fn two_arrivals_with_the_same_first_square_stop_instead_of_hiding_one() {
    let cards = json!({"harpy":harpy(&json!({"attack":6,"defense":6})),
        "whale":minion(&json!({"occupiesSquareArea":2,"connectsTopBottom":true}))});
    let sites: (&[&str], &[&str]) = (&["C4", "C3", "B4", "B3"], &["C1", "C2", "B1", "B2"]);
    let (mut session, foes) = board(&cards, &["harpy"; 3], sites, &[("whale", "B1")]);
    act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "harpy" && d["cell"] == "B1"
    });
    assert_eq!(unit(&session, &foes[0])["location"], "B1");
    let action = session.legal_actions().unwrap().remove(0);
    assert_eq!(action.descriptor["target"]["instanceId"], foes[0]);
    let error = session
        .step(ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("same first square"), "{error}");
}

#[test]
fn nothing_is_asked_about_a_teleport_or_damage_that_cannot_happen() {
    let guarded = |step: Value| {
        let mut card = harpy(&json!({}));
        card["genesisProgram"]["effects"] = json!([{"op":"may","then":1}, step,
            {"op":"heal","who":"controller","amount":1}]);
        card
    };
    let teleport = json!({"op":"teleport","recipients":"target","destination":"source"});
    let hit = json!({"op":"damage","amount":1,"recipients":"target"});
    // A Ward protects the target; one that already stands there is not moved but can be hurt.
    for (step, foe, cell, asked) in [
        (&teleport, "saint", "C2", false),
        (&teleport, "plain", "C3", false),
        (&teleport, "plain", "C2", true),
        (&hit, "saint", "C2", false),
        (&hit, "plain", "C3", true),
    ] {
        let cards = json!({"harpy":guarded(step.clone()),
            "saint":minion(&json!({"ward":true,"defense":4}))});
        let (mut session, foes) = board(&cards, &["harpy"; 3], SHORT, &[(foe, cell)]);
        arrive(&mut session);
        pick(&mut session, &foes[0]);
        assert_eq!(
            state(&session)["phase"] == "ability-choice",
            asked,
            "{step} {foe} {cell}"
        );
        if asked {
            answer(&mut session, false);
        }
        assert_eq!(state(&session)["phase"], "main");
    }
}

#[test]
fn an_avatar_cannot_ask_for_a_target_weaker_than_itself() {
    let program = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"nearby",
            "power":"less-than-source"},
        "effects":[{"op":"damage","amount":1,"recipients":"target"}]});
    let ability = json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":program}});
    let avatar = with(
        json!({"cardType":"avatar","attack":5,"defense":5,"life":20,"drawSpell":false}),
        &ability,
    );
    let load = |card: &str, extra: &Value| {
        let mut value: Value = serde_json::from_str(&manifest(
            &json!({"plain":minion(&json!({}))}),
            &["plain"; 3],
            &["plain"; 3],
        ))
        .unwrap();
        value["cards"][card] = extra.clone();
        value.as_object_mut().unwrap().remove("manifestId");
        value["manifestId"] = json!(identity_hash(&value).unwrap());
        Session::new(&canonical_json(&value).unwrap())
    };
    assert!(load("plain", &minion(&ability)).is_ok());
    let error = load("avatar", &avatar).expect_err("admitted").to_string();
    assert!(error.contains("requires a minion source"), "{error}");
}
