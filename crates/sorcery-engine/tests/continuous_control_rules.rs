//! Continuous control as card data: a source controls every minion of one subtype while it is in
//! the realm with its abilities. Every definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, end_turn, state, types, unit};
use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::contract::{Receipt, Seat};
use sorcery_engine::session::Session;

fn everyone(subtype: &str) -> Value {
    json!({"area":{"realm":{}},"kind":"minion","subtype":subtype})
}

fn minion(extra: &Value) -> Value {
    let mut card = common::minion(&json!({"subtypes":["Mortal"]}));
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn king() -> Value {
    let mut others = everyone("Mortal");
    others["excludeSource"] = json!(true);
    minion(&json!({"attack":4,"defense":4,"staticProgram":{"effects":[
        {"op":"mod-power","amount":1,"recipients":others},
        {"op":"gain-control","recipients":everyone("Mortal")},
    ]}}))
}

fn magic(field: &str, value: &Value) -> Value {
    let mut card = json!({"cardType":"magic","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    card[field] = value.clone();
    card
}

/// Every card a test may name. A manifest keeps the ones its decks and tokens use.
fn library() -> Value {
    let damage = |amount: u8| {
        json!({"effects":[{"op":"damage","amount":amount,
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]})
    };
    let drawing = json!({"effects":[{"op":"draw","zone":"spellbook","count":1}]});
    json!({
        "king": king(),
        "mortal": minion(&json!({})),
        "beast": minion(&json!({"subtypes":["Beast"]})),
        "herald": minion(&json!({"genesisProgram":drawing})),
        "mourner": minion(&json!({"deathriteProgram":drawing})),
        "archer": minion(&json!({"subtypes":["Beast"],"attack":5,"defense":9,
            "strikesFirstWhileAttacking":true})),
        "kill": magic("killTargetMinion", &json!(true)),
        "rain": magic("effectProgram", &damage(3)),
        "storm": magic("effectProgram", &damage(4)),
        "stun": magic("disableTargetNearbyMinionUntilNextTurn", &json!(true)),
        "raise": magic("summonRandomMinionFromAnyCemetery", &json!(true)),
        "muster": magic("effectProgram", &json!({"effects":[
            {"op":"choose-location","relation":"anywhere"},
            {"op":"summon-token","token":"recruit","count":2,"destination":"chosen-location"}]})),
        "lend": magic("effectProgram", &json!({"effects":[
            {"op":"choose-location","relation":"anywhere"},
            {"op":"summon-token","token":"recruit","count":1,"destination":"chosen-location",
                "controller":"opponent"}]})),
        "recruit": minion(&json!({"token":true,"genesisProgram":drawing})),
        "quiet": {"cardType":"aura","silenceMinionsAtAffectedSites":true,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
        "blade": {"cardType":"artifact","manaCost":0,"bearerPowerBonus":1,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
    })
}

fn manifest(seed: u32, north: [&str; 3], south: [&str; 3], library: &Value) -> String {
    let mut cards = json!({
        "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
        "site":{"cardType":"site","elements":["earth"]},
    });
    for id in north.iter().chain(&south) {
        cards[*id] = library[*id].clone();
        if ["muster", "lend"].contains(id) {
            cards["recruit"] = library["recruit"].clone();
        }
    }
    let deck = |spells: [&str; 3]| {
        let spellbook = [spells, spells].concat();
        json!({"avatar":"avatar","atlas":vec!["site";12],"spellbook":spellbook})
    };
    let mut value = json!({
        "schemaVersion":1, "engineVersion":"sorcery-core-v1", "firstSeat":"north", "seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-continuous-control-v1",
            "contentHash":identity_hash(&json!({"fixture":"continuous-control"})).unwrap()},
        "cards":cards,
        "decks":{"north":deck(north),"south":deck(south)}
    });
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

/// Both players hold their three named spells; north's first turn has a site at C4.
fn opened(north: [&str; 3], south: [&str; 3]) -> Session {
    let library = library();
    let sorted = |mut names: Vec<String>| {
        names.sort_unstable();
        names
    };
    let held = |current: &Value, seat: &str| {
        let hand = current["players"][seat]["hand"]["spellbook"].as_array();
        let names = hand.unwrap().iter();
        sorted(
            names
                .map(|card| card["cardId"].as_str().unwrap().to_owned())
                .collect(),
        )
    };
    let wanted = |names: [&str; 3]| sorted(names.map(str::to_owned).to_vec());
    let mut session = (1..=512)
        .find_map(|seed| {
            let session = Session::new(&manifest(seed, north, south, &library)).unwrap();
            let current = state(&session);
            (held(&current, "north") == wanted(north) && held(&current, "south") == wanted(south))
                .then_some(session)
        })
        .expect("bounded seed with the named opening hands");
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C4"
    });
    session
}

fn pass(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    if state(session)["turnNumber"] == 2 {
        act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1");
    }
}

fn summon(session: &mut Session, card: &str) -> (Value, Receipt) {
    let (descriptor, receipt) = act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == "C4"
    });
    (descriptor["cardInstanceId"].clone(), receipt)
}

fn cast_at(session: &mut Session, card: &str, target: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["target"]["instanceId"] == *target
    })
    .1
}

fn cast(session: &mut Session, card: &str) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .1
}

fn side(session: &Session, id: &Value) -> String {
    unit(session, id).expect("a unit in the realm")["controller"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn attack(session: &Session, id: &Value) -> Value {
    session.public_view(Seat::North).unwrap()["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()["attack"]
        .clone()
}

fn hand_size(session: &Session, seat: &str) -> usize {
    state(session)["players"][seat]["hand"]["spellbook"]
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn a_source_takes_the_mortals_already_there_and_the_ones_that_arrive_later() {
    let mut session = opened(["king", "beast", "beast"], ["mortal", "beast", "herald"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    let (beast, _) = summon(&mut session, "beast");
    pass(&mut session);
    let (king, receipt) = summon(&mut session, "king");
    assert_eq!(side(&session, &mortal), "north");
    assert_eq!(side(&session, &beast), "south");
    let change = receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-control-changed")
        .unwrap();
    assert_eq!(change.payload["sourceInstanceId"], king);
    assert_eq!(attack(&session, &mortal), 2);
    assert_eq!(attack(&session, &king), 4);
    checkpoint(&mut session);

    // The arrival's Genesis belongs to the player who controls it by then.
    pass(&mut session);
    let before = (hand_size(&session, "north"), hand_size(&session, "south"));
    let (herald, receipt) = summon(&mut session, "herald");
    assert_eq!(side(&session, &herald), "north");
    let kinds = types(&receipt);
    let at = |kind| kinds.iter().position(|found| *found == kind).unwrap();
    assert!(
        at("minion-control-changed") < at("spell-drawn"),
        "{kinds:?}"
    );
    assert_eq!(hand_size(&session, "north"), before.0 + 1);
    assert_eq!(hand_size(&session, "south"), before.1 - 1);
    checkpoint(&mut session);

    // It entered this turn, so it is ready on north's turn like any other minion.
    assert_eq!(unit(&session, &herald).unwrap()["summoningSickness"], true);
    pass(&mut session);
    assert_eq!(unit(&session, &herald).unwrap()["summoningSickness"], false);
}

/// No continuous control here: sickness ends with the turn for both players' minions.
#[test]
fn a_token_that_enters_for_the_other_player_can_act_on_their_next_turn() {
    let mut session = opened(["lend", "beast", "beast"], ["beast", "beast", "beast"]);
    let (beast, _) = summon(&mut session, "beast");
    cast(&mut session, "lend");
    act(&mut session, |d| d["location"]["cell"] == "C4");
    let units = state(&session)["realm"]["units"].clone();
    let recruit = units
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["cardId"] == "recruit")
        .unwrap()["instanceId"]
        .clone();
    assert_eq!(side(&session, &recruit), "south");
    for id in [&beast, &recruit] {
        assert_eq!(unit(&session, id).unwrap()["summoningSickness"], true);
    }
    pass(&mut session);
    for id in [&beast, &recruit] {
        assert_eq!(unit(&session, id).unwrap()["summoningSickness"], false);
    }
    checkpoint(&mut session);
    let (_, request) = common::find(&session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == recruit
    });
    session.step(request).unwrap();
    assert_eq!(unit(&session, &recruit).unwrap()["tapped"], true);
}

#[test]
fn everything_goes_back_when_the_source_dies_and_the_bonus_ends() {
    let mut session = opened(["king", "kill", "rain"], ["mortal", "mourner", "beast"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    let (mourner, _) = summon(&mut session, "mourner");
    pass(&mut session);
    let (king, _) = summon(&mut session, "king");
    // Three damage leaves both Mortals alive only because of the bonus.
    cast(&mut session, "rain");
    assert_eq!(side(&session, &mortal), "north");
    let before = (hand_size(&session, "north"), hand_size(&session, "south"));
    cast_at(&mut session, "kill", &king);
    assert!(unit(&session, &mortal).is_none());
    assert!(unit(&session, &mourner).is_none());
    // The King had already left, so the Deathrite was south's.
    assert_eq!(hand_size(&session, "north"), before.0 - 1);
    assert_eq!(hand_size(&session, "south"), before.1 + 1);
    checkpoint(&mut session);
}

#[test]
fn a_mortal_that_survives_returns_with_its_damage() {
    let mut session = opened(["king", "kill", "beast"], ["mortal", "beast", "beast"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    pass(&mut session);
    let (king, _) = summon(&mut session, "king");
    let receipt = cast_at(&mut session, "kill", &king);
    assert_eq!(side(&session, &mortal), "south");
    let change = receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-control-changed")
        .unwrap();
    assert_eq!(change.payload["sourceInstanceId"], king);
    assert_eq!(attack(&session, &mortal), 1);
    checkpoint(&mut session);
}

#[test]
fn a_mortal_that_dies_with_the_source_gives_its_deathrite_to_the_sources_player() {
    let mut session = opened(["king", "storm", "beast"], ["mourner", "beast", "beast"]);
    pass(&mut session);
    let (mourner, _) = summon(&mut session, "mourner");
    pass(&mut session);
    let (king, _) = summon(&mut session, "king");
    let before = (hand_size(&session, "north"), hand_size(&session, "south"));
    cast(&mut session, "storm");
    assert!(unit(&session, &king).is_none());
    assert!(unit(&session, &mourner).is_none());
    assert_eq!(hand_size(&session, "north"), before.0);
    assert_eq!(hand_size(&session, "south"), before.1);
    checkpoint(&mut session);
}

#[test]
fn silence_ends_control_and_a_disable_gives_it_back_before_untapping() {
    let mut session = opened(["king", "quiet", "beast"], ["mortal", "beast", "beast"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    pass(&mut session);
    summon(&mut session, "king");
    act(&mut session, |d| {
        d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
    });
    assert_eq!(side(&session, &mortal), "south");
    checkpoint(&mut session);

    let mut session = opened(["king", "stun", "beast"], ["mortal", "beast", "beast"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    pass(&mut session);
    let (king, _) = summon(&mut session, "king");
    cast_at(&mut session, "stun", &king);
    assert_eq!(side(&session, &mortal), "south");
    pass(&mut session);
    // It taps on south's turn, then north's turn begins with the King awake again.
    act(&mut session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == mortal && d["to"]["cell"] == "C4"
    });
    act(&mut session, |d| {
        d["kind"] == "declare-attack" && d["target"]["kind"] == "avatar"
    });
    act(&mut session, |d| {
        d["kind"] == "close-defend" && d["originalTargetParticipates"] == true
    });
    assert_eq!(unit(&session, &mortal).unwrap()["tapped"], true);
    end_turn(&mut session);
    assert_eq!(side(&session, &mortal), "north");
    assert_eq!(unit(&session, &mortal).unwrap()["tapped"], false);
    checkpoint(&mut session);
}

#[test]
fn the_older_of_two_sources_takes_the_younger_whoever_plays_first() {
    // North's is older here.
    let mut session = opened(["king", "kill", "mortal"], ["king", "mortal", "beast"]);
    let (north_king, _) = summon(&mut session, "king");
    pass(&mut session);
    let (south_king, _) = summon(&mut session, "king");
    let (mortal, _) = summon(&mut session, "mortal");
    for id in [&north_king, &south_king, &mortal] {
        assert_eq!(side(&session, id), "north");
    }
    // Both bonuses apply to an ordinary Mortal, and each source gets the other's.
    assert_eq!(attack(&session, &mortal), 3);
    assert_eq!(attack(&session, &south_king), 5);
    pass(&mut session);
    cast_at(&mut session, "kill", &north_king);
    for id in [&south_king, &mortal] {
        assert_eq!(side(&session, id), "south");
    }
    checkpoint(&mut session);

    // South's is older here, so north's own new source goes over at once.
    let mut session = opened(["king", "mortal", "beast"], ["king", "beast", "beast"]);
    let (mortal, _) = summon(&mut session, "mortal");
    pass(&mut session);
    let (south_king, _) = summon(&mut session, "king");
    assert_eq!(side(&session, &mortal), "south");
    pass(&mut session);
    let (north_king, _) = summon(&mut session, "king");
    for id in [&north_king, &south_king, &mortal] {
        assert_eq!(side(&session, id), "south");
    }
    checkpoint(&mut session);
}

#[test]
fn a_raised_minion_returns_to_the_player_it_entered_under() {
    let mut session = opened(["king", "kill", "beast"], ["mortal", "raise", "kill"]);
    // North's King dies and south raises it, so south is the player it entered under.
    let (king, _) = summon(&mut session, "king");
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    assert_eq!(side(&session, &mortal), "north");
    cast_at(&mut session, "kill", &king);
    assert_eq!(side(&session, &mortal), "south");
    cast(&mut session, "raise");
    act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C4"
    });
    let raised = unit(&session, &king).unwrap();
    assert_eq!(
        (raised["controller"].clone(), raised["owner"].clone()),
        (json!("south"), json!("north"))
    );
    checkpoint(&mut session);
}

#[test]
fn tokens_that_arrive_together_change_sides_before_their_genesis() {
    let mut session = opened(["king", "beast", "beast"], ["muster", "beast", "beast"]);
    summon(&mut session, "king");
    pass(&mut session);
    let before = (hand_size(&session, "north"), hand_size(&session, "south"));
    cast(&mut session, "muster");
    act(&mut session, |d| d["location"]["cell"] == "C4");
    // The King's player orders the two Genesis abilities.
    while state(&session)["phase"] == "trigger-order" {
        assert_eq!(state(&session)["decisionSeat"], "north");
        act(&mut session, |d| d["kind"] == "order-triggers");
    }
    let recruits: Vec<_> = state(&session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| unit["cardId"] == "recruit")
        .map(|unit| unit["controller"].clone())
        .collect();
    assert_eq!(recruits, ["north", "north"]);
    assert_eq!(hand_size(&session, "north"), before.0 + 2);
    assert_eq!(hand_size(&session, "south"), before.1 - 1);
    checkpoint(&mut session);
}

#[test]
fn carried_artifacts_go_with_the_minion() {
    let mut session = opened(["king", "beast", "beast"], ["mortal", "blade", "beast"]);
    pass(&mut session);
    let (mortal, _) = summon(&mut session, "mortal");
    act(&mut session, |d| {
        d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == mortal
    });
    pass(&mut session);
    summon(&mut session, "king");
    let bearer = |session: &Session| state(session)["realm"]["artifacts"][0]["bearer"].clone();
    assert_eq!(bearer(&session)["seat"], "north");
    assert_eq!(attack(&session, &mortal), 3);
    checkpoint(&mut session);
}

#[test]
fn a_fight_goes_on_when_first_strikes_kill_the_source() {
    let mut session = opened(["king", "beast", "beast"], ["archer", "mortal", "beast"]);
    let (king, _) = summon(&mut session, "king");
    pass(&mut session);
    let (archer, _) = summon(&mut session, "archer");
    let (mortal, _) = summon(&mut session, "mortal");
    pass(&mut session);
    pass(&mut session);
    act(&mut session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == archer && d["to"]["cell"] == "C4"
    });
    act(&mut session, |d| {
        d["kind"] == "declare-attack" && d["target"]["instanceId"] == king
    });
    act(&mut session, |d| {
        d["kind"] == "defend" && d["unitInstanceId"] == mortal
    });
    act(&mut session, |d| {
        d["kind"] == "close-defend" && d["originalTargetParticipates"] == true
    });
    while state(&session)["phase"] == "allocate" {
        act(&mut session, |d| {
            d["kind"] == "allocate-strike"
                && d["amount"] == if d["targetInstanceId"] == king { 4 } else { 1 }
        });
    }
    assert!(unit(&session, &king).is_none());
    // It changed sides between the two windows and still made its strike, without the bonus.
    assert_eq!(side(&session, &mortal), "south");
    assert_eq!(unit(&session, &mortal).unwrap()["damage"], 1);
    assert_eq!(unit(&session, &archer).unwrap()["damage"], 1);
    checkpoint(&mut session);
}

#[test]
fn a_game_without_continuous_control_keeps_no_arrivals() {
    let mut session = opened(["mortal", "beast", "beast"], ["mortal", "beast", "beast"]);
    summon(&mut session, "mortal");
    assert!(state(&session).get("arrivals").is_none());
}

#[test]
fn only_control_that_arrival_order_settles_loads() {
    let load = |king: &Value, others: &Value| {
        let mut cards = library();
        cards["king"] = king.clone();
        cards["other"] = others.clone();
        Session::new(&manifest(
            1,
            ["king", "other", "beast"],
            ["mortal"; 3],
            &cards,
        ))
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let plain = minion(&json!({}));
    load(&king(), &plain).unwrap();
    let with_query = |query: Value| {
        minion(&json!({"staticProgram":{"effects":[{"op":"gain-control","recipients":query}]}}))
    };
    let changed = |key: &str, value: Value| {
        let mut query = everyone("Mortal");
        query[key] = value;
        with_query(query)
    };
    for refused in [
        with_query(json!("self")),
        with_query(json!({"area":{"realm":{}},"kind":"minion"})),
        changed("controller", json!("enemy")),
        changed("excludeSource", json!(true)),
        changed("orSubtype", json!("Beast")),
        changed("area", json!({"realm":{"region":"surface"}})),
        changed("extra", json!(1)),
        with_query(everyone("Beast")),
        minion(
            &json!({"staticProgram":{"condition":"source-has-ward","effects":[
            {"op":"gain-control","recipients":everyone("Mortal")}]}}),
        ),
        minion(&json!({"staticProgram":{"effects":[
            {"op":"gain-control","recipients":everyone("Mortal"),"duration":"this-turn"}]}})),
        minion(&json!({"staticProgram":{"effects":[
            {"op":"gain-control","recipients":everyone("Mortal")},
            {"op":"gain-control","recipients":everyone("Mortal")}]}})),
    ] {
        assert!(load(&refused, &plain).is_err(), "{refused}");
    }
    let beast_king = minion(&json!({"subtypes":["Beast"],"staticProgram":{"effects":[
        {"op":"gain-control","recipients":everyone("Beast")}]}}));
    assert!(
        load(&king(), &beast_king)
            .unwrap_err()
            .contains("two different")
    );
    for other in [
        magic("gainControlOfTargetEnemyMinionThisTurn", &json!(true)),
        magic("gainControlOfTargetNearbyMinion", &json!(true)),
        minion(&json!({"genesisGainControlOfTappedMinionsHereUntilThisLeaves":true})),
    ] {
        let error = load(&king(), &other).unwrap_err();
        assert!(
            error.contains("another card that changes control"),
            "{error}"
        );
    }
}
