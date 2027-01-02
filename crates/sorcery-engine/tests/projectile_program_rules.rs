//! Projectiles shot by card data: one direction, one or more flights, and hits picked where
//! several units stand. Also draws from the bottom of a deck. Every fixture is synthetic.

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

fn genesis(effects: &Value, extra: &Value) -> Value {
    with(
        minion(extra),
        &json!({"genesisProgram":{"effects":effects}}),
    )
}

fn aim() -> Value {
    json!({"op":"choose-direction"})
}

fn shot(amount: u8) -> Value {
    json!({"op":"projectile","amount":amount})
}

fn manifest(cards: &Value, north: &[&str], south: &[&str]) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let all = with(
        json!({"avatar":avatar,"site":{"cardType":"site","elements":["earth"]}}),
        &cards
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, _)| north.contains(&id.as_str()) || south.contains(&id.as_str()))
            .map(|(id, card)| (id.clone(), card.clone()))
            .collect(),
    );
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":7,
        "authority":{"mode":"synthetic","revisionId":"synthetic-projectile-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"projectile-program"})).unwrap()},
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

fn cast(session: &mut Session, card: &str) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
}

fn shoot(session: &mut Session, direction: &str) -> Receipt {
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability-direction" && d["shotDirection"] == direction
    })
}

fn pick(session: &mut Session, target: &str) -> Receipt {
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == target
    })
}

/// The units offered by the open choice, `None` for declining.
fn offered(session: &Session) -> Vec<Option<String>> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability");
            action.descriptor["target"]["instanceId"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

fn sorted(ids: &[&String]) -> Vec<Option<String>> {
    let mut ids: Vec<_> = ids.iter().map(|id| Some((*id).clone())).collect();
    ids.sort();
    ids
}

/// Every projectile allocation as (target, amount), in event order.
fn allocated(receipt: &Receipt) -> Vec<(String, u64)> {
    receipt
        .events
        .iter()
        .filter(|event| event.event_type == "projectile-damage-allocated")
        .map(|event| {
            (
                event.payload["targetInstanceId"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                event.payload["amount"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
}

fn position(receipt: &Receipt, kind: &str) -> usize {
    types(receipt)
        .iter()
        .position(|found| *found == kind)
        .unwrap_or_else(|| panic!("no {kind} in {:?}", types(receipt)))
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

fn avatar_id(session: &Session, seat: &str) -> String {
    state(session)["players"][seat]["avatar"]["card"]["instanceId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_projectile_stops_at_the_first_location_and_its_controller_picks_the_hit() {
    let cards = json!({"bolt":magic(&json!([aim(), shot(2)]))});
    let (mut session, foes) = board(
        &cards,
        &["bolt"; 3],
        &[("plain", "C3"), ("plain", "C3"), ("plain", "C2")],
    );
    cast(&mut session, "bolt");
    let directions: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| {
            assert_eq!(action.descriptor["origin"], "C4");
            action.descriptor["shotDirection"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(directions, ["east", "north", "south", "west"]);
    let receipt = shoot(&mut session, "south");
    assert!(allocated(&receipt).is_empty());
    assert_eq!(offered(&session), sorted(&[&foes[0], &foes[1]]));
    let receipt = pick(&mut session, &foes[1]);
    assert_eq!(allocated(&receipt), [(foes[1].clone(), 2)]);
    assert!(position(&receipt, "damage-dealt") < position(&receipt, "magic-resolved"));
    assert_eq!(unit(&session, &foes[1])["damage"], 2);
    assert_eq!(unit(&session, &foes[0])["damage"], 0);
    checkpoint(&mut session);

    // A square without a site ends a surface shot, which then does nothing.
    cast(&mut session, "bolt");
    let receipt = shoot(&mut session, "east");
    assert!(allocated(&receipt).is_empty());
    assert!(types(&receipt).contains(&"projectile-shot"));
    assert_eq!(state(&session)["phase"], "main");
}

#[test]
fn stealth_and_allies_beside_the_shooter_are_passed_but_later_allies_are_hit() {
    let cards = json!({
        "bolt":magic(&json!([aim(), shot(2)])),
        "hidden":minion(&json!({"stealth":true})),
    });
    let (mut session, _) = board(
        &cards,
        &["bolt", "plain", "plain"],
        &[("hidden", "C3"), ("plain", "C2")],
    );
    summon(&mut session, "plain", "C4");
    let ally = summon(&mut session, "plain", "C3");
    cast(&mut session, "bolt");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(ally, 2)]);
}

#[test]
fn an_enemy_at_the_shooters_location_is_hit_first_in_any_direction() {
    let cards = json!({"bolt":magic(&json!([aim(), shot(2)]))});
    for direction in ["east", "south"] {
        let (mut session, foes) = board(&cards, &["bolt"; 3], &[("plain", "C4"), ("plain", "C3")]);
        cast(&mut session, "bolt");
        let receipt = shoot(&mut session, direction);
        assert_eq!(allocated(&receipt), [(foes[0].clone(), 2)]);
    }
}

#[test]
fn a_shooting_minion_loses_stealth_on_a_hit_before_deathrites_but_not_on_a_miss() {
    let cards = json!({
        "archer":genesis(&json!([aim(), shot(2)]), &json!({"stealth":true})),
        "dying":minion(&json!({"defense":1,"deathriteDrawSite":true})),
    });
    for (direction, hit) in [("south", true), ("west", false)] {
        let (mut session, foes) = board(&cards, &["archer"; 3], &[("dying", "C3")]);
        let archer = summon(&mut session, "archer", "C4");
        let receipt = shoot(&mut session, direction);
        assert_eq!(types(&receipt).contains(&"stealth-lost"), hit);
        assert_eq!(unit(&session, &archer)["stealthed"], !hit);
        assert_eq!(unit(&session, &foes[0]).is_null(), hit);
        if hit {
            assert!(position(&receipt, "damage-dealt") < position(&receipt, "stealth-lost"));
            assert!(position(&receipt, "stealth-lost") < position(&receipt, "site-drawn"));
        }
        checkpoint(&mut session);
    }
}

#[test]
fn repeated_projectiles_share_a_direction_and_each_settles_before_the_next() {
    let cards = json!({
        "bolts":magic(&json!([aim(), shot(1), shot(1), shot(1)])),
        "dying":minion(&json!({"defense":1,"deathriteDrawSite":true})),
        "warded":minion(&json!({"defense":1,"ward":true})),
    });
    // The first kills, its Deathrite resolves, and the next two fly on to the Warded minion:
    // one breaks the Ward and the other kills.
    let (mut session, foes) = board(&cards, &["bolts"; 3], &[("dying", "C3"), ("warded", "C2")]);
    cast(&mut session, "bolts");
    let receipt = shoot(&mut session, "south");
    assert_eq!(
        allocated(&receipt),
        [
            (foes[0].clone(), 1),
            (foes[1].clone(), 1),
            (foes[1].clone(), 1)
        ]
    );
    let shots: Vec<_> = types(&receipt)
        .iter()
        .enumerate()
        .filter(|(_, kind)| **kind == "projectile-shot")
        .map(|(index, _)| index)
        .collect();
    let drawn = position(&receipt, "site-drawn");
    let broken = position(&receipt, "ward-broken");
    assert!(shots[0] < drawn && drawn < shots[1]);
    assert!(shots[1] < broken && broken < shots[2]);
    assert!(unit(&session, &foes[1]).is_null());
    checkpoint(&mut session);

    // A new hit is offered for each while several units still stand there.
    let (mut session, foes) = board(&cards, &["bolts"; 3], &[("plain", "C3"), ("plain", "C3")]);
    cast(&mut session, "bolts");
    shoot(&mut session, "south");
    for target in [0, 1, 0] {
        assert_eq!(offered(&session), sorted(&[&foes[0], &foes[1]]));
        let receipt = pick(&mut session, &foes[target]);
        assert_eq!(allocated(&receipt), [(foes[target].clone(), 1)]);
    }
    assert_eq!(unit(&session, &foes[0])["damage"], 2);
    assert_eq!(state(&session)["phase"], "main");
}

#[test]
fn piercing_hits_one_unit_at_each_location_in_one_group_and_never_its_shooter() {
    let cards = json!({
        "ray":magic(&json!([aim(), {"op":"projectile","amount":2,"piercing":true}])),
        "dying":minion(&json!({"defense":1,"deathriteDrawSite":true})),
    });
    let (mut session, foes) = board(
        &cards,
        &["ray"; 3],
        &[("dying", "C3"), ("plain", "C2"), ("plain", "C2")],
    );
    let (caster, enemy) = (avatar_id(&session, "north"), avatar_id(&session, "south"));
    cast(&mut session, "ray");
    let receipt = shoot(&mut session, "south");
    assert!(
        allocated(&receipt).is_empty(),
        "no damage before the last hit is picked"
    );
    assert_eq!(offered(&session), sorted(&[&foes[1], &foes[2]]));
    let receipt = pick(&mut session, &foes[2]);
    assert_eq!(
        allocated(&receipt),
        [(foes[0].clone(), 2), (foes[2].clone(), 2), (enemy, 2)]
    );
    assert!(!allocated(&receipt).iter().any(|(id, _)| *id == caster));
    let last_damage = types(&receipt)
        .iter()
        .rposition(|kind| *kind == "damage-dealt")
        .unwrap();
    assert!(last_damage < position(&receipt, "site-drawn"));
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 18);
}

fn pass_to_draw(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn summon_giant(session: &mut Session, card: &str, cells: &[&str]) -> String {
    let receipt = act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cells"] == json!(cells)
    });
    receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-summoned")
        .unwrap()
        .payload["instanceId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn piercing_never_hits_a_unit_on_several_locations_twice() {
    let cards = json!({
        "ray":magic(&json!([aim(), {"op":"projectile","amount":2,"piercing":true}])),
        "giant":minion(&json!({"occupiesSquareArea":2})),
    });
    let mut full = cards.clone();
    full["plain"] = minion(&json!({}));
    let mut session = Session::new(&manifest(&full, &["ray"; 3], &["giant"; 3])).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    for cell in ["C4", "C1", "C3", "C2", "B3", "B2"] {
        play_site(&mut session, cell);
        if cell != "B2" {
            end_turn(&mut session);
        }
    }
    let giant = summon_giant(&mut session, "giant", &["B2", "B3", "C2", "C3"]);
    pass_to_draw(&mut session);
    let enemy = avatar_id(&session, "south");
    cast(&mut session, "ray");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(giant, 2), (enemy, 2)]);
}

#[test]
fn a_shooter_on_several_locations_picks_the_one_its_projectile_leaves_from() {
    let cards = json!({
        "giant":genesis(&json!([aim(), shot(2)]), &json!({"occupiesSquareArea":2})),
        "plain":minion(&json!({})),
    });
    // From C3 the shot passes the ally there and hits C2. From C4 it meets the ally on C3:
    // only allies at the location it leaves from are passed, and the shooter itself always is.
    for (origin, hits_ally) in [("C3", false), ("C4", true)] {
        let (mut session, foes) = board(&cards, &["giant", "plain", "plain"], &[("plain", "C2")]);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "B3"
        });
        pass_to_draw(&mut session);
        pass_to_draw(&mut session);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "B4"
        });
        let ally = summon(&mut session, "plain", "C3");
        summon_giant(&mut session, "giant", &["B3", "B4", "C3", "C4"]);
        assert_eq!(session.legal_actions().unwrap().len(), 16);
        checkpoint(&mut session);
        let receipt = act(&mut session, |d| {
            d["kind"] == "choose-ability-direction"
                && d["shotDirection"] == "south"
                && d["origin"] == origin
        });
        let target = if hits_ally { ally } else { foes[0].clone() };
        assert_eq!(allocated(&receipt), [(target, 2)]);
    }
}

#[test]
fn a_projectile_stays_in_its_shooters_region() {
    let cards = json!({"mole":genesis(
        &json!([aim(), shot(2)]), &json!({"burrowing":true}))});
    let (mut session, _) = board(&cards, &["mole"; 3], &[("plain", "C4"), ("plain", "C3")]);
    let below = |session: &mut Session, cell: &str| {
        act(session, |d| {
            d["kind"] == "summon-minion" && d["cell"] == cell && d["region"] == "underground"
        })
    };
    below(&mut session, "C3");
    shoot(&mut session, "east");
    let first = state(&session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["cardId"] == "mole")
        .unwrap()["instanceId"]
        .as_str()
        .unwrap()
        .to_owned();
    below(&mut session, "C4");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(first, 2)]);
}

#[test]
fn an_amount_by_location_counts_the_shooters_own_first_and_empty_ones_too() {
    let cards = json!({"lance":magic(&json!([aim(),
        {"op":"projectile","amount":[3,2,1],"piercing":true,"optionalDamage":true}]))});
    let (mut session, foes) = board(&cards, &["lance"; 3], &[("plain", "C3"), ("plain", "C2")]);
    cast(&mut session, "lance");
    shoot(&mut session, "south");
    assert_eq!(offered(&session), [Some(foes[0].clone()), None]);
    pick(&mut session, &foes[0]);
    assert_eq!(unit(&session, &foes[0])["damage"], 2);
    let receipt = pick(&mut session, &foes[1]);
    // C4 holds nothing it can hit but uses up the 3, and C1 is out of reach.
    assert_eq!(allocated(&receipt), [(foes[1].clone(), 1)]);
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 20);

    cast(&mut session, "lance");
    shoot(&mut session, "south");
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"].is_null()
    });
    let receipt = pick(&mut session, &foes[1]);
    assert_eq!(allocated(&receipt), [(foes[1].clone(), 1)]);
    checkpoint(&mut session);
}

#[test]
fn an_amount_by_location_settles_deaths_before_the_next_location() {
    let cards = json!({
        "lance":magic(&json!([aim(), {"op":"projectile","amount":[3,2,1],"piercing":true}])),
        "dying":minion(&json!({"defense":1,"deathriteDrawSite":true})),
    });
    let (mut session, foes) = board(&cards, &["lance"; 3], &[("dying", "C3"), ("plain", "C2")]);
    cast(&mut session, "lance");
    let receipt = shoot(&mut session, "south");
    assert_eq!(
        allocated(&receipt),
        [(foes[0].clone(), 2), (foes[1].clone(), 1)]
    );
    let second = types(&receipt)
        .iter()
        .rposition(|kind| *kind == "projectile-damage-allocated")
        .unwrap();
    assert!(position(&receipt, "site-drawn") < second);
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "projectile-shot")
            .count(),
        1
    );
}

#[test]
fn declined_damage_still_counts_as_a_hit_on_a_unit_met_again() {
    let cards = json!({
        "lance":magic(&json!([aim(),
            {"op":"projectile","amount":[3,2,1],"piercing":true,"optionalDamage":true}])),
        "giant":minion(&json!({"occupiesSquareArea":2})),
    });
    let mut session = Session::new(&manifest(&cards, &["lance"; 3], &["giant"; 3])).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    for cell in ["C4", "C1", "C3", "C2", "B3", "B2"] {
        play_site(&mut session, cell);
        if cell != "B2" {
            end_turn(&mut session);
        }
    }
    let giant = summon_giant(&mut session, "giant", &["B2", "B3", "C2", "C3"]);
    pass_to_draw(&mut session);
    cast(&mut session, "lance");
    shoot(&mut session, "south");
    assert_eq!(offered(&session), [Some(giant), None]);
    let receipt = act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"].is_null()
    });
    assert!(allocated(&receipt).is_empty());
    assert_eq!(state(&session)["phase"], "main");
}

#[test]
fn a_named_element_marks_the_damage_without_making_it_magic() {
    let burn = json!([aim(), {"op":"projectile","amount":2,"element":"fire"}]);
    let cards = json!({
        "burner":genesis(&burn, &json!({})),
        "fireproof":minion(&json!({"preventsDamageFrom":"fire-magic"})),
    });
    let (mut session, foes) = board(&cards, &["burner"; 3], &[("fireproof", "C3")]);
    summon(&mut session, "burner", "C4");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(foes[0].clone(), 2)]);
    let event = &receipt.events[position(&receipt, "projectile-damage-allocated")];
    assert_eq!(event.payload["element"], "fire");
    assert_eq!(unit(&session, &foes[0])["damage"], 2);
}

#[test]
fn an_end_of_turn_program_shoots_before_the_turn_ends() {
    let cards = json!({"drake":minion(&json!({
        "atEndOfControllerTurnProgram":{"effects":[aim(), shot(1)]}}))});
    let (mut session, foes) = board(&cards, &["drake"; 3], &[("plain", "C3")]);
    summon(&mut session, "drake", "C4");
    let receipt = end_turn(&mut session);
    assert!(!types(&receipt).contains(&"turn-ended"));
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(foes[0].clone(), 1)]);
    assert!(position(&receipt, "damage-dealt") < position(&receipt, "turn-ended"));
}

#[test]
fn drawing_from_the_bottom_takes_the_last_card_and_an_empty_deck_loses() {
    let effects = json!([{"op":"draw","zone":"spellbook","count":1,"from":"bottom"}]);
    let cards = json!({"diver":genesis(&effects, &json!({})), "plain":minion(&json!({}))});
    let deck: Vec<_> = vec!["diver"; 5];
    let mut session = Session::new(&manifest(&cards, &deck, &["plain"; 3])).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    play_site(&mut session, "C4");
    let book = state(&session)["players"]["north"]["spellbook"].clone();
    assert_eq!(book.as_array().unwrap().len(), 2);
    for left in [1, 0] {
        summon(&mut session, "diver", "C4");
        let player = state(&session)["players"]["north"].clone();
        assert_eq!(player["spellbook"].as_array().unwrap().len(), left);
        assert_eq!(player["spellbook"], json!(book.as_array().unwrap()[..left]));
        checkpoint(&mut session);
    }
    summon(&mut session, "diver", "C4");
    assert_eq!(state(&session)["terminal"]["reason"], "deck_empty");
    assert_eq!(state(&session)["terminal"]["loser"], "north");
}

#[test]
fn malformed_or_misplaced_projectiles_are_rejected_at_load() {
    let load =
        |card: Value| Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3]));
    assert!(load(magic(&json!([aim(), shot(1)]))).is_ok());
    for effects in [
        json!([shot(1)]),
        json!([shot(1), aim()]),
        json!([aim(), shot(0)]),
        json!([aim(), {"op":"projectile"}]),
        json!([aim(), {"op":"if","then":3,"condition":{"exists":{"atLeast":1,
            "query":{"area":{"realm":{}}}}}}, {"op":"if","then":1,"condition":{"exists":{"atLeast":1,
            "query":{"area":{"realm":{}}}}}}, {"op":"draw","zone":"atlas","count":1}, shot(1)]),
        json!([aim(), {"op":"projectile","amount":256}]),
        json!([aim(), {"op":"projectile","amount":1,"range":0}]),
        json!([aim(), {"op":"projectile","amount":[3,2,1]}]),
        json!([aim(), {"op":"projectile","amount":[],"piercing":true}]),
        json!([aim(), {"op":"projectile","amount":[1,0],"piercing":true}]),
        json!([aim(), {"op":"projectile","amount":[1,1,1,1,1,1],"piercing":true}]),
        json!([aim(), {"op":"projectile","amount":1,"optionalDamage":true}]),
        json!([aim(), {"op":"projectile","amount":{"sites":{"area":"realm","controller":"any"}}}]),
        json!([aim(), {"op":"projectile","amount":1,"element":"fire"}]),
        json!([{"op":"choose-direction","relation":"adjacent"}, shot(1)]),
        json!([aim(), {"op":"if","then":1,"condition":{"exists":{"atLeast":1,
            "query":{"area":{"realm":{}}}}}}, shot(1)]),
        json!([{"op":"draw","zone":"spellbook","count":1,"from":"middle"}]),
        json!([{"op":"draw","zone":"spellbook","count":1,"from":{"bottom":null}}]),
    ] {
        assert!(load(magic(&effects)).is_err(), "{effects}");
    }
    for element in [json!("metal"), json!({"fire":null}), Value::Null] {
        let effects = json!([aim(), {"op":"projectile","amount":1,"element":element}]);
        assert!(load(genesis(&effects, &json!({}))).is_err(), "{effects}");
    }
    let deathrite = with(
        minion(&json!({})),
        &json!({"deathriteProgram":{"effects":[aim(), shot(1)]}}),
    );
    assert!(load(deathrite).is_err());
}

#[test]
fn an_activated_projectile_ends_stealth_on_its_hit_before_deathrites() {
    let cards = json!({
        "archer":minion(&json!({"stealth":true,"activatedProgram":{"cost":[],
            "limit":"once-per-turn","program":{"effects":[aim(), shot(5)]}}})),
        "martyr":minion(&json!({"deathriteProgram":{"effects":[
            {"op":"draw","zone":"atlas","count":1}]}})),
    });
    let (mut session, foes) = board(&cards, &["archer"; 3], &[("martyr", "C2")]);
    let archer = summon(&mut session, "archer", "C3");
    act(&mut session, |d| d["kind"] == "activate-program");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), [(foes[0].clone(), 5)]);
    assert!(position(&receipt, "stealth-lost") < position(&receipt, "site-drawn"));
    assert_eq!(unit(&session, &archer)["stealthed"], false);
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "stealth-lost")
            .count(),
        1
    );
}

#[test]
fn a_minion_that_dies_of_a_returning_shooters_lost_bonus_joins_the_death_wave() {
    // North steals the archer, whose bonus keeps the frail ally alive through the hit. Its
    // Stealth ends with the damage, it goes home, and the ally dies with the martyr.
    let cards = json!({
        "steal":{"cardType":"magic","manaCost":0,"gainControlOfTargetEnemyMinionUntilStealthLost":true,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
        "archer":minion(&json!({            "staticProgram":{"effects":[{"op":"mod-power","amount":3,"recipients":{
                "area":"source","relation":"nearby","controller":"allied","excludeSource":true}}]},
            "activatedProgram":{"cost":[],"limit":"once-per-turn","program":{"effects":[aim(),
                {"op":"projectile","amount":2,"piercing":true}]}}})),
        "frail":minion(&json!({"defense":1,"deathriteProgram":{"effects":[
            {"op":"draw","zone":"atlas","count":1}]}})),
        "martyr":minion(&json!({"defense":1,"deathriteProgram":{"effects":[
            {"op":"draw","zone":"atlas","count":1}]}})),
    });
    let (mut session, foes) = board(
        &cards,
        &["steal", "frail", "plain"],
        &[("archer", "C3"), ("martyr", "C1")],
    );
    act(&mut session, |d| {
        d["cardId"] == "steal" && d["target"]["instanceId"] == *foes[0]
    });
    let frail = summon(&mut session, "frail", "C2");
    act(&mut session, |d| d["kind"] == "activate-program");
    shoot(&mut session, "south");
    let receipt = pick(&mut session, &foes[1]);
    assert_eq!(
        allocated(&receipt),
        [(frail.clone(), 2), (foes[1].clone(), 2)]
    );
    assert_eq!(unit(&session, &foes[0])["controller"], "south");
    assert_eq!(unit(&session, &frail), Value::Null);
    // One wave: both Deathrites resolve before either minion leaves.
    let last = &types(&receipt)[types(&receipt).len() - 4..];
    assert_eq!(
        last,
        ["site-drawn", "site-drawn", "minion-died", "minion-died"]
    );
    checkpoint(&mut session);
}

#[test]
fn a_hit_whose_damage_is_declined_still_ends_the_shooters_stealth() {
    let cards = json!({"archer":genesis(&json!([aim(),
        {"op":"projectile","amount":2,"piercing":true,"optionalDamage":true}]),
        &json!({"stealth":true}))});
    let (mut session, _) = board(&cards, &["archer"; 3], &[("plain", "C2")]);
    let archer = summon(&mut session, "archer", "C3");
    let mut receipt = shoot(&mut session, "south");
    while state(&session)["phase"] == "ability-choice" {
        checkpoint(&mut session);
        receipt = act(&mut session, |d| {
            d["kind"] == "choose-ability" && d["target"].is_null()
        });
    }
    assert_eq!(allocated(&receipt), []);
    assert_eq!(unit(&session, &archer)["stealthed"], false);
}

#[test]
fn a_large_ally_is_passed_for_the_whole_flight_only_when_it_shares_the_starting_square() {
    let cards = json!({
        "giant":minion(&json!({"occupiesSquareArea":2,"defense":9})),
        "archer":genesis(&json!([aim(), shot(2)]), &json!({})),
        "plain":minion(&json!({})),
    });
    // The giant covers C2 and C3. From C3 it is beside the shooter; from C4 it is in the way.
    for (from, hits_ally) in [("C3", false), ("C4", true)] {
        let (mut session, _) = board(&cards, &["giant", "archer", "plain"], &[]);
        play_site(&mut session, "B3");
        pass_to_draw(&mut session);
        play_site(&mut session, "B2");
        pass_to_draw(&mut session);
        let giant = summon_giant(&mut session, "giant", &["B2", "B3", "C2", "C3"]);
        summon(&mut session, "archer", from);
        let receipt = shoot(&mut session, "south");
        let target = if hits_ally {
            giant
        } else {
            avatar_id(&session, "south")
        };
        assert_eq!(allocated(&receipt), [(target, 2)], "{from}");
    }
}

#[test]
fn a_declined_hit_ends_stealth_before_the_next_location_is_reached() {
    let cards = json!({"archer":genesis(&json!([aim(),
        {"op":"projectile","amount":[3,2,1],"piercing":true,"optionalDamage":true}]),
        &json!({"stealth":true}))});
    let (mut session, foes) = board(&cards, &["archer"; 3], &[("plain", "C3"), ("plain", "C2")]);
    let archer = summon(&mut session, "archer", "C4");
    shoot(&mut session, "south");
    assert_eq!(offered(&session), [Some(foes[0].clone()), None]);
    assert_eq!(unit(&session, &archer)["stealthed"], true);
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"].is_null()
    });
    checkpoint(&mut session);
    assert_eq!(offered(&session), [Some(foes[1].clone()), None]);
    assert_eq!(unit(&session, &archer)["stealthed"], false);
}
