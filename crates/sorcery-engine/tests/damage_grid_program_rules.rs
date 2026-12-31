//! Damage printed as a grid of numbered squares, from a chosen direction, a target location or
//! the place a projectile hit. Every fixture is synthetic.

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
        "authority":{"mode":"synthetic","revisionId":"synthetic-damage-grid-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"damage-grid-program"})).unwrap()},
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

fn position(receipt: &Receipt, kind: &str) -> usize {
    types(receipt)
        .iter()
        .position(|found| *found == kind)
        .unwrap_or_else(|| panic!("no {kind} in {:?}", types(receipt)))
}

fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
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

fn square(forward: i8, side: i8, amount: u8) -> Value {
    json!({"forward":forward,"side":side,"amount":amount})
}

fn grid(anchor: &str, squares: &[Value]) -> Value {
    json!({"op":"damage-grid","anchor":anchor,"squares":squares})
}

/// Five ahead, a row of three threes behind it and a row of five ones behind that.
fn cone() -> Value {
    let mut squares = vec![square(1, 0, 5)];
    squares.extend((-1..=1).map(|side| square(2, side, 3)));
    squares.extend((-2..=2).map(|side| square(3, side, 1)));
    grid("shot-origin", &squares)
}

/// `center` in the middle, `edge` on its four sides and `corner` on the diagonals.
fn blast(anchor: &str, center: u8, edge: u8, corner: u8) -> Value {
    let mut squares = Vec::new();
    for forward in -1..=1_i8 {
        for side in -1..=1_i8 {
            let amount =
                [center, edge, corner][usize::from((forward.abs() + side.abs()).unsigned_abs())];
            if amount > 0 {
                squares.push(square(forward, side, amount));
            }
        }
    }
    grid(anchor, &squares)
}

fn targeted(effects: &Value) -> Value {
    with(
        magic(&json!([])),
        &json!({"effectProgram":{"effects":effects,
        "selection":{"kind":"location","relation":"anywhere"}}}),
    )
}

fn aim_at(session: &mut Session, card: &str, cell: &str) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == card
            && d["targetLocation"] == json!({"cell":cell,"region":"surface"})
    })
}

/// Every grid allocation as (target, amount), sorted by target.
fn allocated(receipt: &Receipt) -> Vec<(String, u64)> {
    receipt
        .events
        .iter()
        .filter(|event| event.event_type == "grid-damage-allocated")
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

fn by_target(mut hits: Vec<(String, u64)>) -> Vec<(String, u64)> {
    hits.sort();
    hits
}

#[test]
fn a_cone_follows_the_direction_hits_allies_and_spares_its_own_starting_square() {
    let cards = json!({"cone":magic(&json!([aim(), cone()])),
        "ghost":minion(&json!({"stealth":true}))});
    let (mut session, foes) = board(
        &cards,
        &["cone", "plain", "plain"],
        &[("plain", "C3"), ("ghost", "C2")],
    );
    let ally = summon(&mut session, "plain", "C3");
    let bystander = summon(&mut session, "plain", "C4");
    let enemy = avatar_id(&session, "south");
    cast(&mut session, "cone");
    let receipt = shoot(&mut session, "south");
    assert_eq!(
        allocated(&receipt),
        by_target(vec![
            (foes[0].clone(), 5),
            (ally.clone(), 5),
            (foes[1].clone(), 3),
            (enemy, 1)
        ])
    );
    assert_eq!(unit(&session, &bystander)["damage"], 0);
    assert_eq!(unit(&session, &foes[0]), Value::Null);
    assert_eq!(unit(&session, &ally), Value::Null);
    assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 20);
    checkpoint(&mut session);
}

#[test]
fn a_cone_facing_away_from_everyone_damages_nobody() {
    let cards = json!({"cone":magic(&json!([aim(), cone(),
        {"op":"draw","zone":"atlas","count":1}]))});
    let (mut session, _) = board(&cards, &["cone"; 3], &[("plain", "C3")]);
    cast(&mut session, "cone");
    let receipt = shoot(&mut session, "north");
    assert_eq!(allocated(&receipt), []);
    position(&receipt, "site-drawn");
}

#[test]
fn a_grid_turns_with_its_direction() {
    let cards = json!({"hook":magic(&json!([aim(), grid("shot-origin", &[square(1, -1, 2), square(1, 1, 2)])]))});
    for (direction, hit) in [("south", true), ("east", false)] {
        let (mut session, _) = board(&cards, &["hook", "plain", "plain"], &[]);
        play_site(&mut session, "B3");
        let ally = summon(&mut session, "plain", "B3");
        cast(&mut session, "hook");
        let receipt = shoot(&mut session, direction);
        let expected = if hit { vec![(ally, 2)] } else { Vec::new() };
        assert_eq!(allocated(&receipt), expected, "{direction}");
    }
}

#[test]
fn a_targeted_grid_lands_as_one_group_around_the_target_location() {
    // The minion that dies on the center draws only after everyone has been damaged.
    let cards = json!({
        "burst":targeted(&json!([blast("target", 7, 5, 3)])),
        "martyr":minion(&json!({"deathriteProgram":{"effects":[
            {"op":"draw","zone":"atlas","count":1}]}})),
    });
    let (mut session, foes) = board(&cards, &["burst"; 3], &[("martyr", "C3"), ("plain", "C2")]);
    let caster = avatar_id(&session, "north");
    let receipt = aim_at(&mut session, "burst", "C3");
    assert_eq!(
        allocated(&receipt),
        by_target(vec![
            (foes[0].clone(), 7),
            (foes[1].clone(), 5),
            (caster, 5)
        ])
    );
    let last_damage = types(&receipt)
        .iter()
        .rposition(|kind| *kind == "damage-dealt")
        .unwrap();
    assert!(last_damage < position(&receipt, "site-drawn"));
    assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 15);
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 20);
    checkpoint(&mut session);
}

#[test]
fn a_projectile_without_damage_leaves_its_grid_where_it_hit() {
    let cards =
        json!({"ball":magic(&json!([aim(), {"op":"projectile"}, blast("impact", 4, 2, 0)]))});
    let (mut session, foes) = board(&cards, &["ball"; 3], &[("plain", "C2"), ("plain", "C2")]);
    let enemy = avatar_id(&session, "south");
    cast(&mut session, "ball");
    shoot(&mut session, "south");
    let receipt = pick(&mut session, &foes[1]);
    // Both units at the impact are damaged, whichever was hit.
    assert_eq!(
        allocated(&receipt),
        by_target(vec![(foes[0].clone(), 4), (foes[1].clone(), 4), (enemy, 2)])
    );
    assert!(!types(&receipt).contains(&"projectile-damage-allocated"));
    checkpoint(&mut session);
}

#[test]
fn a_projectile_that_hits_nothing_leaves_no_grid() {
    let cards =
        json!({"ball":magic(&json!([aim(), {"op":"projectile"}, blast("impact", 4, 2, 0)]))});
    let (mut session, _) = board(&cards, &["ball"; 3], &[("plain", "C3")]);
    cast(&mut session, "ball");
    let receipt = shoot(&mut session, "north");
    assert_eq!(allocated(&receipt), []);
    position(&receipt, "projectile-shot");
}

#[test]
fn a_miss_forgets_where_an_earlier_projectile_hit() {
    let cards = json!({"twice":magic(&json!([aim(), {"op":"projectile","amount":5},
        {"op":"projectile"}, blast("impact", 4, 2, 0)]))});
    let (mut session, foes) = board(&cards, &["twice"; 3], &[("plain", "C4")]);
    cast(&mut session, "twice");
    // The first projectile kills the only unit north of the caster, so the second hits nothing.
    let receipt = shoot(&mut session, "north");
    assert_eq!(unit(&session, &foes[0]), Value::Null);
    assert_eq!(allocated(&receipt), []);
}

#[test]
fn a_shooter_without_damage_of_its_own_still_loses_stealth_on_a_hit() {
    let cards = json!({"bomber":genesis(&json!([aim(), {"op":"projectile"}, blast("impact", 4, 2, 0)]),
        &json!({"stealth":true}))});
    let (mut session, foes) = board(&cards, &["bomber"; 3], &[("plain", "C2")]);
    let bomber = summon(&mut session, "bomber", "C3");
    let enemy = avatar_id(&session, "south");
    let receipt = shoot(&mut session, "south");
    // The hit is an interaction, but only the grid's damage lands before Stealth ends.
    assert!(position(&receipt, "grid-damage-allocated") < position(&receipt, "stealth-lost"));
    // The grid reaches the shooter too.
    assert_eq!(
        allocated(&receipt),
        by_target(vec![(foes[0].clone(), 4), (bomber, 2), (enemy, 2)])
    );
}

#[test]
fn a_unit_on_several_numbered_squares_takes_damage_from_each() {
    let cards = json!({
        "burst":targeted(&json!([blast("target", 7, 5, 3)])),
        "giant":minion(&json!({"occupiesSquareArea":2,"defense":40,"takesLessDamage":1})),
        "plain":minion(&json!({})),
    });
    let mut session = Session::new(&manifest(&cards, &["burst"; 3], &["giant"; 3])).unwrap();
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
    let caster = avatar_id(&session, "north");
    let receipt = aim_at(&mut session, "burst", "C3");
    assert_eq!(
        allocated(&receipt),
        by_target(vec![(giant.clone(), 7 + 5 + 5 + 3), (caster, 5)])
    );
    // Each square's damage is reduced on its own: 6, 4, 4 and 2.
    assert_eq!(unit(&session, &giant)["damage"], 16);
}

#[test]
fn a_site_destroying_grid_also_damages_from_each_square() {
    let cards = json!({
        "crater":{"cardType":"magic","manaCost":0,"destroyTargetSite":true,
            "discardSiteAsAdditionalCost":true,
            "damageUnitsAboveAndBelowTargetSiteByManhattanDistance":[7,5,3,1,1],
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
        "giant":minion(&json!({"occupiesSquareArea":2,"defense":40,"takesLessDamage":1})),
        "plain":minion(&json!({})),
    });
    let mut session = Session::new(&manifest(&cards, &["crater"; 3], &["giant"; 3])).unwrap();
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
    let site = state(&session)["realm"]["sites"]["C3"]["instanceId"].clone();
    assert!(site.is_string());
    let receipt = act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "crater"
            && d.to_string().contains(site.as_str().unwrap())
    });
    let hit = receipt
        .events
        .iter()
        .find(|event| {
            event.event_type == "magic-damage-allocated"
                && event.payload["targetInstanceId"] == giant
        })
        .unwrap();
    assert_eq!(hit.payload["amount"], 20);
    // Each square's damage is reduced on its own: 6, 4, 4 and 2.
    assert_eq!(unit(&session, &giant)["damage"], 16);
}

#[test]
fn a_source_on_several_squares_picks_one_and_may_burn_itself_but_a_caster_may_not() {
    let open = |card: Value| {
        let cards = json!({"spell":magic(&json!([aim(), cone()])),
            "plain":minion(&json!({})), "giant":card});
        let (mut session, _) = board(&cards, &["giant", "spell", "spell"], &[]);
        play_site(&mut session, "B3");
        pass_to_draw(&mut session);
        pass_to_draw(&mut session);
        play_site(&mut session, "B4");
        let giant = summon_giant(&mut session, "giant", &["B3", "B4", "C3", "C4"]);
        (session, giant)
    };
    let giant = json!({"occupiesSquareArea":2,"defense":40});
    let (mut session, id) = open(genesis(&json!([aim(), cone()]), &giant));
    checkpoint(&mut session);
    assert_eq!(session.legal_actions().unwrap().len(), 16);
    let receipt = act(&mut session, |d| {
        d["origin"] == "C4" && d["shotDirection"] == "south"
    });
    // C3 is directly ahead; its other squares are outside the cone.
    assert!(allocated(&receipt).contains(&(id, 5)));
    // Which square a spell is cast from is fixed while casting, which is not recorded yet.
    let (mut session, id) = open(with(minion(&giant), &json!({"spellcaster":true})));
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            action.descriptor["kind"] == "cast-magic" && action.descriptor.to_string().contains(&id)
        })
        .unwrap();
    let request = ActionRequest {
        action_id: action.action_id.to_string(),
        seat: action.seat,
        state_version: action.state_version,
    };
    assert!(session.step(request).is_err());
}

#[test]
fn a_grid_stays_in_its_anchors_region() {
    let cards = json!({"mole":genesis(&json!([aim(), cone()]), &json!({"burrowing":true}))});
    let (mut session, _) = board(&cards, &["mole"; 3], &[("plain", "C2")]);
    let summoned = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C3" && d["region"] == "underground"
    });
    position(&summoned, "minion-summoned");
    let receipt = shoot(&mut session, "south");
    assert_eq!(allocated(&receipt), []);
}

#[test]
fn malformed_or_misplaced_grids_are_rejected_at_load() {
    let load =
        |card: Value| Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3]));
    let bare = || json!({"op":"projectile"});
    let burst = || blast("impact", 4, 2, 0);
    let one = |square: Value| json!([aim(), grid("shot-origin", &[square])]);
    assert!(load(magic(&json!([aim(), cone()]))).is_ok());
    assert!(load(magic(&json!([aim(), bare(), burst()]))).is_ok());
    assert!(load(targeted(&json!([blast("target", 7, 5, 3)]))).is_ok());
    for effects in [
        json!([cone(), aim()]),
        json!([burst()]),
        json!([aim(), burst()]),
        json!([aim(), bare()]),
        json!([aim(), burst(), bare()]),
        json!([aim(), bare(), {"op":"projectile","amount":1}, burst()]),
        json!([aim(), {"op":"projectile","amount":null}, burst()]),
        json!([aim(), {"op":"projectile","piercing":true}, burst()]),
        json!([aim(), {"op":"projectile","amount":1,"piercing":true}, burst()]),
        json!([blast("target", 7, 5, 3)]),
        json!([aim(), grid("shot-origin", &[])]),
        json!([aim(), grid("caster", &[square(1, 0, 1)])]),
        json!([aim(), {"op":"damage-grid","anchor":{"shot-origin":null},"squares":[square(1, 0, 1)]}]),
        json!([aim(), {"op":"damage-grid","anchor":"shot-origin"}]),
        json!([aim(), {"op":"damage-grid","anchor":"shot-origin","squares":[square(1, 0, 1)],"range":1}]),
        json!([
            aim(),
            grid("shot-origin", &[square(1, 0, 1), square(1, 0, 2)])
        ]),
        one(square(1, 0, 0)),
        one(square(5, 0, 1)),
        one(square(1, 1, 1)),
        json!([
            aim(),
            grid("shot-origin", &[square(0, -5, 1), square(0, 5, 1)])
        ]),
        one(json!({"forward":1,"amount":1})),
        one(json!({"forward":1,"side":0,"amount":1,"region":"surface"})),
        json!([aim(), {"op":"if","then":1,"condition":{"exists":{"atLeast":1,
            "query":{"area":{"realm":{}}}}}}, cone()]),
    ] {
        assert!(load(magic(&effects)).is_err(), "{effects}");
    }
    // A grid may be turned and mirrored, so only a chosen direction may tell its sides apart.
    let ring = |amounts: [u8; 4]| {
        [
            square(1, 0, amounts[0]),
            square(0, 1, amounts[1]),
            square(-1, 0, amounts[2]),
            square(0, -1, amounts[3]),
        ]
    };
    let swirl = [
        square(1, 2, 1),
        square(-2, 1, 1),
        square(-1, -2, 1),
        square(2, -1, 1),
    ];
    assert!(load(targeted(&json!([grid("target", &ring([1; 4]))]))).is_ok());
    for squares in [
        ring([1, 2, 1, 2]).to_vec(),
        ring([1, 2, 3, 2]).to_vec(),
        swirl.to_vec(),
    ] {
        assert!(load(targeted(&json!([grid("target", &squares)]))).is_err());
        let ball = json!([aim(), bare(), grid("impact", &squares)]);
        assert!(load(magic(&ball)).is_err());
    }
    assert!(
        load(magic(&json!([
            aim(),
            grid("shot-origin", &ring([1, 2, 3, 2]))
        ])))
        .is_ok()
    );
    assert!(load(magic(&json!([aim(), grid("shot-origin", &swirl)]))).is_err());
    let deathrite = with(
        minion(&json!({})),
        &json!({"deathriteProgram":{"effects":[aim(), cone()]}}),
    );
    assert!(load(deathrite).is_err());
}

#[test]
fn an_activated_grid_ends_stealth_before_deathrites() {
    let cards = json!({
        "wyrm":minion(&json!({"stealth":true,"activatedProgram":{"cost":[],
            "limit":"once-per-turn","program":{"effects":[aim(), cone()]}}})),
        "martyr":minion(&json!({"deathriteProgram":{"effects":[
            {"op":"draw","zone":"atlas","count":1}]}})),
    });
    let (mut session, _) = board(&cards, &["wyrm"; 3], &[("martyr", "C2")]);
    summon(&mut session, "wyrm", "C3");
    act(&mut session, |d| d["kind"] == "activate-program");
    let receipt = shoot(&mut session, "south");
    assert!(position(&receipt, "grid-damage-allocated") < position(&receipt, "stealth-lost"));
    assert!(position(&receipt, "stealth-lost") < position(&receipt, "site-drawn"));
}

#[test]
fn a_stealthed_minion_whose_genesis_burns_someone_is_revealed() {
    let cards = json!({"wyrm":genesis(&json!([aim(), cone()]), &json!({"stealth":true}))});
    for (direction, revealed) in [("south", true), ("north", false)] {
        // North's own Avatar on C4 is one square ahead of C3 when facing north.
        let from = if revealed { "C3" } else { "C4" };
        let (mut session, _) = board(&cards, &["wyrm"; 3], &[("plain", "C2")]);
        let wyrm = summon(&mut session, "wyrm", from);
        let receipt = shoot(&mut session, direction);
        assert_eq!(allocated(&receipt).is_empty(), !revealed);
        assert_eq!(unit(&session, &wyrm)["stealthed"], !revealed);
    }
}

#[test]
fn a_minion_that_disabled_itself_deals_no_grid_or_projectile_damage() {
    let nap = json!({"op":"disable","duration":"until-your-next-turn",
        "recipients":{"query":{"area":"source","kind":"minion"}}});
    let blast = json!({"op":"damage-grid","anchor":"shot-origin",
        "squares":[{"forward":1,"side":0,"amount":3}]});
    let shot = json!({"op":"projectile","amount":3});
    for (last, awake) in [
        (&blast, true),
        (&blast, false),
        (&shot, true),
        (&shot, false),
    ] {
        let mut effects = vec![json!({"op":"choose-direction"})];
        if !awake {
            effects.push(nap.clone());
        }
        effects.push(last.clone());
        let cards = json!({"dragon":genesis(&json!(effects), &json!({}))});
        let (mut session, foes) = board(&cards, &["dragon"; 3], &[("plain", "C3")]);
        summon(&mut session, "dragon", "C4");
        shoot(&mut session, "south");
        assert_eq!(
            unit(&session, &foes[0])["damage"],
            if awake { 3 } else { 0 },
            "{last}"
        );
    }
}
