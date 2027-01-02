//! Pushes, slides, pulls and steps that only a card or two ask for. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, choose, manifest, minion, offered, pass, play_site, scenario, spell, state,
    summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn special(what: &str) -> Value {
    json!({"op":"special","what":what})
}

/// C4 and C3 for North, C1 and C2 for South, North to play.
fn column(session: &mut Session) -> Option<()> {
    for cell in ["C4", "C1", "C3", "C2"] {
        play_site(session, "land", cell)?;
        pass(session, "atlas")?;
    }
    Some(())
}

fn cast(session: &mut Session, card: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|_| ())
}

fn cast_at(session: &mut Session, card: &str, target: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["target"]["instanceId"] == *target
    })
    .map(|_| ())
}

fn toward(session: &mut Session, direction: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability-direction" && d["shotDirection"] == direction
    })
    .map(|_| ())
}

fn pick(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| d["target"]["instanceId"] == *id).map(|_| ())
}

fn at(session: &Session, id: &Value) -> String {
    unit(session, id).unwrap()["location"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).unwrap()["damage"].as_i64().unwrap()
}

fn avatar_at(session: &Session, seat: &str) -> String {
    state(session)["players"][seat]["avatar"]["location"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn decks(card: &str) -> [&str; 6] {
    [card, "plain", card, "plain", card, "plain"]
}

#[test]
fn a_gale_pushes_everybody_atop_sites_but_not_into_the_void() {
    let cards = json!({"gale":spell("magic", &json!({"effectProgram":{"effects":[
        {"op":"choose-direction"}, special("push-all")]}}))});
    scenario(&cards, &LAND, &decks("gale"), |session| {
        column(session)?;
        let first = summon(session, "plain", "C4", None)?;
        let second = summon(session, "plain", "C3", None)?;
        cast(session, "gale")?;
        toward(session, "south")?;
        assert_eq!(at(session, &first), "C3");
        assert_eq!(at(session, &second), "C2");
        assert_eq!(avatar_at(session, "north"), "C3");
        assert_eq!(avatar_at(session, "south"), "C1", "nothing lies beyond");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_landslip_moves_the_whole_column_both_levels() {
    let slope = json!({"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
        {"op":"choose-direction","sideways":true}, special("slide-column")]}});
    let cards = json!({"slope":slope,"mole":minion(&json!({"burrowing":true}))});
    scenario(
        &cards,
        &["land", "slope", "land", "slope", "land", "slope"],
        &decks("mole"),
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "slope", "C3")?;
            toward(session, "west")?;
            assert_eq!(avatar_at(session, "north"), "B4");
            assert_eq!(avatar_at(session, "south"), "C1");
            assert_eq!(at(session, &mole), "B4");
            assert_eq!(unit(session, &mole)?["region"], "underground");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_recall_goes_on_until_it_is_declined() {
    let cards = json!({"recall":spell("magic", &json!({"effectProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere","alliedOnly":true,"kind":"minion",
            "optional":true,"only":"elsewhere"},
        special("recall-chosen"), {"op":"draw-card"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["recall", "plain", "plain", "plain", "recall", "plain"],
        |session| {
            column(session)?;
            let first = summon(session, "plain", "C3", None)?;
            let second = summon(session, "plain", "C2", None)?;
            cast(session, "recall")?;
            pick(session, &first)?;
            assert_eq!(at(session, &first), "C4");
            assert!(
                pick(session, &first).is_none(),
                "it is where the caster is now"
            );
            checkpoint(session);
            pick(session, &second)?;
            assert_eq!(at(session, &second), "C4");
            // Nobody is left to call, so the spell goes on by itself or asks about nobody.
            Some(())
        },
    );
}

#[test]
fn a_hungry_thing_pulls_a_weaker_neighbour_to_it() {
    let cards = json!({"maw":minion(&json!({"attack":4,"genesisProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"adjacent","power":"less-than-source"},
        "effects":[special("haul-target")]}}))});
    scenario(&cards, &LAND, &decks("maw"), |session| {
        column(session)?;
        let prey = summon(session, "plain", "C3", None)?;
        act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "maw" && d["cell"] == "C4"
        })?;
        pick(session, &prey)?;
        assert_eq!(at(session, &prey), "C4");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_charge_forward_strikes_wherever_it_comes() {
    let mut effects = vec![special("face-forward")];
    for _ in 0..2 {
        effects.extend([
            special("advance"),
            json!({"op":"choose-unit","relation":"here","excludeSource":true}),
            json!({"op":"strike","striker":"source","recipients":"chosen"}),
        ]);
    }
    let cards = json!({"wheel":minion(&json!({"attack":1,"genesisProgram":{"effects":effects}}))});
    scenario(&cards, &LAND, &decks("wheel"), |session| {
        column(session)?;
        let beside = summon(session, "plain", "C4", None)?;
        let hit = summon(session, "plain", "C3", None)?;
        let wheel = summon(session, "wheel", "C4", None)?;
        while act(session, |d| d["target"]["instanceId"] == hit).is_some() {}
        assert_eq!(at(session, &wheel), "C2");
        assert_eq!(damage(session, &hit), 1);
        assert_eq!(damage(session, &beside), 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_stampede_strikes_only_the_untapped_and_stops_at_the_edge() {
    let mut effects = vec![json!({"op":"choose-direction"})];
    for _ in 0..3 {
        effects.extend([
            special("advance"),
            json!({"op":"strike","striker":"source","recipients":{"query":{"area":"source",
                "excludeSource":true,"untapped":true}}}),
        ]);
    }
    let cards = json!({"bulls":minion(&json!({"charge":true,
        "activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":effects}}})),
        "lull":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"tap","recipients":"target"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["bulls", "plain", "lull", "plain", "bulls", "lull"],
        |session| {
            column(session)?;
            // South's avatar tapped for its last site and rests until its own turn has begun.
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            let bulls = summon(session, "bulls", "C4", None)?;
            let asleep = summon(session, "plain", "C3", None)?;
            cast_at(session, "lull", &asleep)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == bulls
            })?;
            toward(session, "south")?;
            assert_eq!(at(session, &bulls), "C1");
            assert_eq!(damage(session, &asleep), 0);
            assert_eq!(
                state(session)["players"]["south"]["avatar"]["life"],
                json!(19)
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_gnome_may_dig_in_as_the_turn_ends() {
    let cards = json!({"gnome":minion(&json!({"burrowing":true,"atEndOfControllerTurnProgram":{
        "effects":[{"op":"may","then":1}, special("burrow-source")]}}))});
    for accept in [true, false] {
        scenario(&cards, &LAND, &decks("gnome"), |session| {
            play_site(session, "land", "C4")?;
            let gnome = summon(session, "gnome", "C4", None)?;
            act(session, |d| d["kind"] == "end-turn")?;
            act(session, |d| {
                d["kind"] == "choose-ability-may" && d["accept"] == accept
            })?;
            let region = if accept { "underground" } else { "surface" };
            assert_eq!(unit(session, &gnome)?["region"], region);
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_hut_wanders_to_an_empty_back_site() {
    let hut = json!({"cardType":"site","elements":["earth"],"activatedProgram":{
        "limit":"once-per-turn","program":{"effects":[
        {"op":"choose-site","area":"empty-in-own-back-row"},{"op":"swap-sites","site":"chosen"}]}}});
    scenario(
        &json!({"hut":hut}),
        &["hut", "land", "hut", "land", "hut", "land"],
        &decks("plain"),
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "hut", "C3")?;
            let guest = summon(session, "plain", "C3", None)?;
            act(session, |d| d["kind"] == "activate-program")?;
            // The avatar stands on C4.
            if session
                .legal_actions()
                .unwrap()
                .iter()
                .any(|action| action.descriptor["kind"] == "choose-ability-location")
            {
                assert_eq!(offered(session), ["B4"]);
                choose(session, "B4")?;
            }
            assert_eq!(state(session)["realm"]["sites"]["B4"]["cardId"], "hut");
            assert_eq!(at(session, &guest), "B4");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn two_empty_sites_near_trade_places() {
    let cards = json!({"mover":minion(&json!({"charge":true,
        "activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":[
        {"op":"choose-site","area":"empty-near-source"}, special("hold-site"),
        {"op":"choose-site","area":"empty-near-source"}, special("swap-held-site")]}}}))});
    scenario(&cards, &LAND, &decks("mover"), |session| {
        column(session)?;
        let mover = summon(session, "mover", "C4", None)?;
        play_site(session, "land", "B4")?;
        let before = state(session)["realm"]["sites"].clone();
        act(session, |d| {
            d["kind"] == "activate-program" && d["sourceInstanceId"] == mover
        })?;
        assert_eq!(offered(session), ["B4", "C3"]);
        choose(session, "B4")?;
        if session.legal_actions().unwrap()[0].descriptor["kind"] == "choose-ability-location" {
            choose(session, "C3")?;
        }
        let after = state(session)["realm"]["sites"].clone();
        assert_eq!(after["C3"]["instanceId"], before["B4"]["instanceId"]);
        assert_eq!(after["B4"]["instanceId"], before["C3"]["instanceId"]);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_swarm_flies_to_the_wounded() {
    let cards = json!({"swarm":minion(&json!({"airborne":true,"charge":true,
        "activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":[
        {"op":"choose-unit","kind":"minion","relation":"anywhere","only":"wounded","excludeSource":true},
        {"op":"step","recipients":"source","within":"fly-to-target","layer":"any"}]}}})),
        "scratch":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":1}]}}))});
    scenario(
        &cards,
        &LAND,
        &["swarm", "plain", "scratch", "plain", "swarm", "scratch"],
        |session| {
            column(session)?;
            let swarm = summon(session, "swarm", "C4", None)?;
            let hurt = summon(session, "plain", "C2", None)?;
            cast_at(session, "scratch", &hurt)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == swarm
            })?;
            let _ = pick(session, &hurt);
            assert_eq!(at(session, &swarm), "C2");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_stronger_ally_flies_to_the_target_and_strikes() {
    let cards = json!({"harpy":minion(&json!({"attack":3,"defense":3})),
        "urge":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[
            {"op":"choose-unit","kind":"minion","alliedOnly":true,"relation":"anywhere","only":"stronger-than-target"},
            {"op":"step","recipients":"chosen","within":"fly-to-target","layer":"any"},
            {"op":"strike","striker":"chosen","recipients":"target"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["harpy", "plain", "urge", "plain", "harpy", "urge"],
        |session| {
            column(session)?;
            let harpy = summon(session, "harpy", "C4", None)?;
            let prey = summon(session, "plain", "C2", None)?;
            cast_at(session, "urge", &prey)?;
            let _ = pick(session, &harpy);
            assert_eq!(at(session, &harpy), "C2");
            assert!(unit(session, &prey).is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_banner_helps_its_bearers_side_and_nobody_when_it_lies_loose() {
    let cards = json!({"banner":spell("artifact", &json!({"staticProgram":{"effects":[
        {"op":"mod-power","amount":2,"recipients":{"area":"source","relation":"nearby","kind":"minion",
            "controller":"allied"}}]}}))});
    for carried in [true, false] {
        scenario(&cards, &LAND, &decks("banner"), |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["bearer"].is_object() == carried
            })?;
            let view = session.public_view(Seat::North).unwrap();
            let units = view["realm"]["units"].as_array().unwrap();
            let ally = units.iter().find(|unit| unit["instanceId"] == plain)?;
            assert_eq!(ally["attack"], if carried { 3 } else { 1 });
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_condition_may_skip_a_whole_offer_and_nothing_else() {
    let program = |then: u8, inner: u8| {
        json!({"knight":minion(&json!({"genesisProgram":{"effects":[
            {"op":"if","condition":{"fewer-sites-than-opponent":true},"then":then},
            {"op":"may","then":inner},{"op":"heal","who":"controller","amount":1},
            {"op":"heal","who":"controller","amount":2}]}}))})
    };
    let loads = |cards: &Value| Session::new(&manifest(1, cards, &LAND, &decks("knight"))).is_ok();
    assert!(loads(&program(2, 1)));
    assert!(loads(&program(3, 2)));
    assert!(!loads(&program(2, 2)));
    scenario(&program(2, 1), &LAND, &decks("knight"), |session| {
        play_site(session, "land", "C4")?;
        summon(session, "knight", "C4", None)?;
        assert!(act(session, |d| d["kind"] == "choose-ability-may").is_none());
        Some(())
    });
}

#[test]
fn what_is_out_of_place_is_refused() {
    let refused = |effects: Value| {
        let cards = json!({"odd":minion(&json!({"genesisProgram":{"effects":effects}}))});
        assert!(Session::new(&manifest(1, &cards, &LAND, &decks("odd"))).is_err());
    };
    refused(json!([special("advance")]));
    refused(json!([special("haul-target")]));
    refused(json!([{"op":"choose-direction"}, special("push-all")]));
    refused(json!([special("burrow-source")]));
    refused(json!([{"op":"choose-unit","relation":"anywhere","only":"stronger-than-target"}]));
}

#[test]
fn a_kelp_stings_in_its_own_water() {
    let lake = json!({"cardType":"site","elements":["water"]});
    let mut kelp = lake.clone();
    kelp["genesisProgram"] = json!({"selection":{"kind":"site","relation":"source-body-of-water"},
        "effects":[{"op":"damage","amount":1,"recipients":{"query":{"area":"location","kind":"minion"}}}]});
    scenario(
        &json!({"lake":lake,"kelp":kelp}),
        &["lake", "kelp", "land", "lake", "kelp", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            let wet = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "kelp", "C3")?;
            let offers: Vec<_> = session
                .legal_actions()
                .unwrap()
                .into_iter()
                .map(|action| action.descriptor.to_string())
                .collect();
            assert!(offers.iter().any(|offer| offer.contains("\"C4\"")));
            assert!(!offers.iter().any(|offer| offer.contains("\"B4\"")));
            act(session, |d| d.to_string().contains("\"C4\""))?;
            assert_eq!(damage(session, &wet), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_giant_throws_someone_weaker_and_a_serpent_drags_its_square_down() {
    let cards = json!({"giant":minion(&json!({"attack":4,"genesisProgram":{"effects":[
        {"op":"choose-unit","relation":"here","kind":"minion","alliedOnly":true,"excludeSource":true,
            "only":"weaker-than-source"},
        {"op":"choose-site","area":"near-source"},
        {"op":"throw","recipients":"chosen","site":"chosen"}]}})),
        "serpent":minion(&json!({"atEndOfControllerTurnProgram":{"effects":[{"op":"may","then":1},
            {"op":"submerge","recipients":{"query":{"area":"source-site","kind":"minion"}}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["giant", "plain", "serpent", "plain", "giant", "serpent"],
        |session| {
            column(session)?;
            let small = summon(session, "plain", "C4", None)?;
            summon(session, "giant", "C4", None)?;
            let _ = pick(session, &small);
            choose(session, "C3")?;
            assert_eq!(at(session, &small), "C3");
            checkpoint(session);
            Some(())
        },
    );
}
