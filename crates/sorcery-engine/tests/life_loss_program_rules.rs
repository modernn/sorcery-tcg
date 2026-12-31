//! An authored Genesis makes each player lose life for the sites that player controls
//! near the source, loaded from card data and played through engine-issued actions.
//! Every fixture definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::session::{Session, StepResult};

fn manifest(seed: u32) -> String {
    let mut leech = json!({"cardType":"minion", "attack":1, "defense":3, "manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}, "summonToAnySite":true});
    leech["genesisProgram"] = json!({"effects":[
        {"op":"lose-life", "who":"each",
            "amount":{"sites":{"area":"near-source","controller":"allied"}}},
        {"op":"draw","zone":"spellbook","count":1}
    ]});
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let site = json!({"cardType":"site","elements":["earth"]});
    let mut value = json!({
        "schemaVersion":1, "engineVersion":"sorcery-core-v1", "firstSeat":"north", "seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-life-loss-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"life-loss-program"})).unwrap()},
        "cards":{"avatar":avatar,"site":site,"leech":leech},
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":vec!["leech";12]},
            "south":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":vec!["leech";12]}
        }
    });
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Receipt {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|a| predicate(&a.descriptor))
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

fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

#[test]
fn authored_genesis_life_loss_counts_each_players_sites_near_the_source() {
    let mut session = Session::new(&manifest(1)).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    // North holds C4 and C3; South holds C1 and C2. Only C2 is near C3 for South.
    for round in 0..2 {
        if round > 0 {
            act(&mut session, |d| {
                d["kind"] == "draw" && d["zone"] == "atlas"
            });
        }
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == ["C4", "C3"][round]
        });
        act(&mut session, |d| d["kind"] == "end-turn");
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == ["C1", "C2"][round]
        });
        act(&mut session, |d| d["kind"] == "end-turn");
    }
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    checkpoint(&mut session);
    let before = [life(&session, "north"), life(&session, "south")];
    let hand = |session: &Session| {
        state(session)["players"]["north"]["hand"]["spellbook"]
            .as_array()
            .unwrap()
            .len()
    };
    let cards = hand(&session);
    let mut replayed = session.clone();
    let receipt = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "leech" && d["cell"] == "C3"
    });
    let lost: Vec<_> = receipt
        .events
        .iter()
        .filter(|event| event.event_type == "avatar-life-lost")
        .map(|event| {
            (
                event.payload["seat"].clone(),
                event.payload["amount"].clone(),
            )
        })
        .collect();
    assert_eq!(
        lost,
        vec![(json!("north"), json!(2)), (json!("south"), json!(1))]
    );
    assert_eq!(life(&session, "north"), before[0] - 2);
    assert_eq!(life(&session, "south"), before[1] - 1);
    // The program continues after the count: one card left the hand, one was drawn.
    assert_eq!(hand(&session), cards);
    checkpoint(&mut session);

    // The same action on a restored copy produces the same receipt and state.
    checkpoint(&mut replayed);
    let again = act(&mut replayed, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "leech" && d["cell"] == "C3"
    });
    assert_eq!(again.events.len(), receipt.events.len());
    assert_eq!(state(&replayed), state(&session));
}
