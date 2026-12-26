use super::*;
use crate::ims_run::store::proposals::Derived;

fn start(db: &Store) -> (String, i64) {
    let choice = AgentChoice {
        provider: "ollama".into(),
        model: "test".into(),
        reasoning_effort: None,
        reasoning_by_phase: Default::default(),
    };
    let (v, _) = db
        .create_run("p", "key", "manifest", "i1", &choice)
        .unwrap();
    let epoch = db.claim(&v.run_id).unwrap();
    (v.run_id, epoch)
}

/// (object id, type, title, cited sentence)
type Object<'a> = (&'a str, &'a str, &'a str, &'a str);

/// One activity with the given objects. Equal sentences are one and the same passage.
fn draft(process: &str, revision: i64, title: &str, activity: &str, objects: &[Object]) -> Value {
    let source = |n: usize, quote: &str| {
        json!({"id":format!("s{n}"),"sourceId":format!("doc-{}", &digest(quote)[..12]),
            "textVersion":digest(quote),"startChar":0,"endChar":quote.chars().count(),"quote":quote})
    };
    let mut sources = vec![source(0, &format!("{title}: {activity}."))];
    let mut found = vec![];
    let mut relations = vec![];
    for (n, (id, kind, name, quote)) in objects.iter().enumerate() {
        sources.push(source(n + 1, quote));
        let evidence = json!([format!("s{}", n + 1)]);
        let mut object = json!({"id":id,"type":kind,"title":name,"evidence":evidence});
        if *kind == "requirement" {
            object["statement"] = json!(quote);
        }
        found.push(object);
        let edge = match *kind {
            "role" => "RACI_RESPONSIBLE",
            "requirement" => "CONTROLS",
            "businessObject" => "FLOW",
            _ => "IS_USED_BY",
        };
        relations.push(
            json!({"id":format!("e{n}"),"from":id,"to":"a1","type":edge,"evidence":evidence}),
        );
    }
    json!({"schemaVersion":1,"processId":process,"revision":revision,"language":"sv_SE",
        "title":title,"sources":sources,
        "activities":[{"id":"a1","title":activity,"evidence":["s0"]}],
        "objects":found,"relations":relations,"openQuestions":[]})
}

fn save(db: &Store, run: &str, epoch: i64, p: &Value) {
    let texts: BTreeMap<String, String> = list(p, "sources")
        .iter()
        .map(|s| (field(s, "sourceId").into(), field(s, "quote").into()))
        .collect();
    db.save_verified(run, epoch, p, "manifest", |id| Ok(texts[id].clone()))
        .unwrap();
}

fn node(db: &Store, run: &str, name: &str) -> crate::ims_run::store::proposals::ResultVersion {
    db.ims_result(run, name).unwrap().unwrap()
}

fn id(db: &Store, run: &str, key: &str) -> String {
    let member = node(db, run, &format!("catalog/member/{key}"));
    assert!(member.current, "{key}");
    field(&member.payload, "catalogId").into()
}

fn entry(db: &Store, run: &str, key: &str) -> Value {
    node(db, run, &format!("catalog/entry/{}", id(db, run, key))).payload
}

fn question(db: &Store, run: &str) -> Option<Question> {
    db.catalog_question(run, &BTreeSet::new()).unwrap()
}

fn answer_all(db: &Store, run: &str, epoch: i64, answer: Answer) -> usize {
    let mut asked = 0;
    while let Some(q) = question(db, run) {
        db.judge_identity(run, epoch, &q, answer, "bedömt").unwrap();
        asked += 1;
        assert!(asked < 20);
    }
    asked
}

const APP_A: &str = "Handläggaren registrerar ärendet i Ärendeportalen.";
const APP_B: &str = "Klagomål läggs in i ärendeportalen av kundtjänst.";

#[test]
fn one_application_in_two_processes_is_one_entry_and_a_template_is_not() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    save(
        &db,
        &run,
        e,
        &draft(
            "p1",
            1,
            "Hantera ärende",
            "Registrera ärende",
            &[
                ("app", "application", "Ärendeportalen", APP_A),
                (
                    "doc",
                    "core_document",
                    "Ärendeportalen",
                    "Fyll i mallen Ärendeportalen.",
                ),
            ],
        ),
    );
    save(
        &db,
        &run,
        e,
        &draft(
            "p2",
            1,
            "Hantera klagomål",
            "Registrera klagomål",
            &[("app", "application", "ärendeportalen", APP_B)],
        ),
    );
    assert_eq!(id(&db, &run, "p1/app"), id(&db, &run, "p2/app"));
    assert_ne!(id(&db, &run, "p1/app"), id(&db, &run, "p1/doc"));
    assert!(question(&db, &run).is_none(), "no model question is needed");

    let joint = entry(&db, &run, "p1/app");
    assert_eq!(
        joint["aliases"],
        json!(["Ärendeportalen", "ärendeportalen"])
    );
    assert_eq!(joint["activities"].as_array().unwrap().len(), 2);
    let quotes: Vec<_> = list(&joint, "members")
        .iter()
        .map(|m| field(&m["evidence"][0], "quote"))
        .collect();
    assert_eq!(quotes, [APP_A, APP_B]);
    let report = db.catalog(&run).unwrap();
    assert_eq!(report["shared"].as_array().unwrap().len(), 1);
    assert!(
        db.decide_identity(&run, e, "p1/app", "p1/doc", "same", "x")
            .is_err()
    );
}

const WORKDAYS: &str = "Anmälan registreras inom två arbetsdagar.";
const CALENDAR: &str = "Anmälan registreras inom två kalenderdagar.";

#[test]
fn differently_worded_deadlines_are_never_joined_automatically() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    for (process, sentence) in [("p1", WORKDAYS), ("p2", CALENDAR)] {
        save(
            &db,
            &run,
            e,
            &draft(
                process,
                1,
                process,
                "Registrera anmälan",
                &[("k", "requirement", "Tidsfrist", sentence)],
            ),
        );
    }
    // Same process work, so the two processes are asked about as well.
    let mut asked_requirement = false;
    while let Some(q) = question(&db, &run) {
        let answer = if q.kind == "requirement" {
            asked_requirement = true;
            assert_eq!(q.candidates.len(), 1);
            Answer::Same(0)
        } else {
            Answer::NoneOfThem
        };
        db.judge_identity(&run, e, &q, answer, "lika").unwrap();
    }
    assert!(asked_requirement);
    assert_ne!(id(&db, &run, "p1/k"), id(&db, &run, "p2/k"));
    let report = db.catalog(&run).unwrap();
    let pending = report["pendingK10"].as_array().unwrap();
    assert_eq!(pending.len(), 1, "{report}");
    assert_eq!(pending[0]["choice"], "uncertain");
    assert_eq!(entry(&db, &run, "p1/k")["statements"], json!([WORKDAYS]));
    assert_eq!(entry(&db, &run, "p2/k")["statements"], json!([CALENDAR]));
}

#[test]
fn one_requirement_cited_twice_is_joined_and_translations_are_kept() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    for process in ["p1", "p2"] {
        save(
            &db,
            &run,
            e,
            &draft(
                process,
                1,
                process,
                process,
                &[("k", "requirement", "Tidsfrist", WORKDAYS)],
            ),
        );
    }
    assert_eq!(id(&db, &run, "p1/k"), id(&db, &run, "p2/k"));
    let english = "The report is registered within two working days.";
    let mut p = draft(
        "p3",
        1,
        "Register report",
        "Register the report",
        &[("k", "requirement", "Deadline", english)],
    );
    p["language"] = json!("en_GB");
    p["objects"][0]["titles"] = json!({"sv_SE":"Svarstid"});
    save(&db, &run, e, &p);
    assert_ne!(id(&db, &run, "p1/k"), id(&db, &run, "p3/k"));
    db.decide_identity(&run, e, "p1/k", "p3/k", "same", "Samma krav på två språk")
        .unwrap();
    let joint = entry(&db, &run, "p3/k");
    assert_eq!(
        joint["names"],
        json!({"en_GB":["Deadline"],"sv_SE":["Svarstid","Tidsfrist"]})
    );
    assert_eq!(joint["statements"], json!([WORKDAYS, english]));
}

#[test]
fn processes_are_judged_on_their_work_and_responsibility() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    let onboarding = |process: &str, activity: &str, role: &str| {
        draft(
            process,
            1,
            "Onboarda medarbetare",
            activity,
            &[("r", "role", role, &format!("{role} ansvarar."))],
        )
    };
    save(
        &db,
        &run,
        e,
        &onboarding("hr", "Skapa anställningsakt", "HR-specialist"),
    );
    save(
        &db,
        &run,
        e,
        &onboarding("it", "Skapa användarkonto", "IT-tekniker"),
    );
    let q = question(&db, &run).unwrap();
    assert_eq!(q.kind, "process");
    assert_eq!(q.item["activities"], json!(["Skapa användarkonto"]));
    assert_eq!(q.item["responsible"], json!(["IT-tekniker"]));
    assert_eq!(q.candidates[0].1["responsible"], json!(["HR-specialist"]));
    db.judge_identity(&run, e, &q, Answer::NoneOfThem, "olika ansvar")
        .unwrap();
    assert_ne!(id(&db, &run, "hr"), id(&db, &run, "it"));
    assert!(
        question(&db, &run).is_none(),
        "a judged pair is not asked again"
    );

    // The same process described for a second area is built once.
    save(
        &db,
        &run,
        e,
        &onboarding("hr2", "Skapa anställningsakt", "HR-specialist"),
    );
    let q = question(&db, &run).unwrap();
    assert_eq!(q.candidates.len(), 2);
    db.judge_identity(&run, e, &q, Answer::Same(0), "samma arbete")
        .unwrap();
    let report = db.catalog(&run).unwrap();
    let processes = report["processes"].as_array().unwrap();
    assert_eq!(processes.len(), 2, "{report}");
    assert_eq!(processes[0]["build"], "hr");
    assert_eq!(processes[0]["drafts"], json!(["hr", "hr2"]));
}

fn derive(db: &Store, run: &str, epoch: i64, name: &str, parent: &str) {
    let inputs = Inputs::from([(parent.into(), node(db, run, parent).fingerprint)]);
    let base = db.ims_result(run, name).unwrap().map_or(0, |v| v.version);
    db.save_result(
        run,
        epoch,
        Derived {
            node: name,
            base,
            payload: &json!({"checked":true}),
            inputs: &inputs,
        },
    )
    .unwrap();
}

/// Three processes that each handle an "Anmälan", described differently.
fn three(db: &Store, run: &str, epoch: i64) {
    for (process, sentence) in [
        ("p1", "En anmälan kommer in."),
        ("p2", "Anmälan granskas."),
        ("p3", "Anmälan arkiveras."),
    ] {
        save(
            db,
            run,
            epoch,
            &draft(
                process,
                1,
                process,
                process,
                &[("b", "businessObject", "Anmälan", sentence)],
            ),
        );
    }
    assert_eq!(answer_all(db, run, epoch, Answer::Same(0)), 2);
}

#[test]
fn a_decision_taken_back_touches_only_what_it_concerns() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    three(&db, &run, e);
    let joint = id(&db, &run, "p1/b");
    assert_eq!(id(&db, &run, "p3/b"), joint);
    for (name, key) in [
        ("handover/a", "p1/b"),
        ("handover/b", "p2/b"),
        ("handover/c", "p3/b"),
    ] {
        derive(&db, &run, e, name, &format!("catalog/member/{key}"));
    }
    derive(
        &db,
        &run,
        e,
        "review/entry",
        &format!("catalog/entry/{joint}"),
    );

    db.decide_identity(&run, e, "p1/b", "p3/b", "different", "Annan anmälan")
        .unwrap();
    assert_eq!(id(&db, &run, "p1/b"), joint);
    assert_eq!(id(&db, &run, "p2/b"), joint);
    assert_ne!(id(&db, &run, "p3/b"), joint);
    assert!(node(&db, &run, "handover/a").current);
    assert!(node(&db, &run, "handover/b").current);
    assert!(!node(&db, &run, "handover/c").current);
    assert!(!node(&db, &run, "review/entry").current);
    assert!(
        question(&db, &run).is_none(),
        "the model cannot undo a person"
    );

    // And it can be taken back again.
    db.decide_identity(&run, e, "p1/b", "p3/b", "same", "Fel av mig")
        .unwrap();
    assert_eq!(id(&db, &run, "p3/b"), joint);
}

#[test]
fn splitting_keeps_the_rest_together_under_the_same_id() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    three(&db, &run, e);
    let joint = id(&db, &run, "p1/b");
    db.split_identity(&run, e, "p1/b", "Felaktigt sammanförd")
        .unwrap();
    assert_ne!(id(&db, &run, "p1/b"), joint);
    assert_eq!(id(&db, &run, "p2/b"), joint);
    assert_eq!(id(&db, &run, "p3/b"), joint);
    assert!(question(&db, &run).is_none());
    assert!(db.split_identity(&run, e, "p1/b", "igen").is_err());
}

#[test]
fn a_regenerated_draft_keeps_ids_and_a_persons_decision() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    let app = |process: &str, revision, object: &str, quote: &str| {
        draft(
            process,
            revision,
            process,
            process,
            &[(object, "application", "Portalen", quote)],
        )
    };
    save(&db, &run, e, &app("p1", 1, "app", "Portalen används."));
    save(&db, &run, e, &app("p2", 1, "app", "Portalen nyttjas."));
    let joint = id(&db, &run, "p1/app");
    // The first occurrence goes away. The entry keeps its id.
    save(&db, &run, e, &draft("p1", 2, "p1", "p1", &[]));
    assert!(!node(&db, &run, "catalog/member/p1/app").current);
    assert_eq!(id(&db, &run, "p2/app"), joint);
    // A renumbered object gets the id back.
    save(&db, &run, e, &app("p2", 2, "x7", "Portalen nyttjas."));
    assert_eq!(id(&db, &run, "p2/x7"), joint);

    save(&db, &run, e, &app("p1", 3, "app", "Portalen används."));
    db.decide_identity(&run, e, "p1/app", "p2/x7", "different", "Två instanser")
        .unwrap();
    assert_ne!(id(&db, &run, "p1/app"), id(&db, &run, "p2/x7"));
    save(
        &db,
        &run,
        e,
        &app("p1", 4, "app", "Portalen används dagligen."),
    );
    assert_ne!(id(&db, &run, "p1/app"), id(&db, &run, "p2/x7"));
    // The decision follows the object when the draft numbers it anew.
    save(
        &db,
        &run,
        e,
        &app("p1", 5, "y9", "Portalen används dagligen."),
    );
    assert_ne!(id(&db, &run, "p1/y9"), id(&db, &run, "p2/x7"));
}

#[test]
fn a_symbol_is_bound_once_and_only_under_a_mandate() {
    let db = Store::open_memory();
    let (run, e) = start(&db);
    save(
        &db,
        &run,
        e,
        &draft(
            "p1",
            1,
            "p1",
            "p1",
            &[
                ("app", "application", "Portalen", "Portalen används."),
                ("r", "role", "Handläggare", "Handläggare ansvarar."),
            ],
        ),
    );
    let member = |key: &str| node(&db, &run, &format!("catalog/member/{key}")).fingerprint;
    let symbol = Uuid::new_v4().to_string();
    let receipt = |kind: &str| json!({"repositoryId":"repo","symbolId":symbol,"objectType":kind});
    let bind =
        |key: &str, hash: String, receipt: Value| db.bind_catalog(&run, e, key, &hash, &receipt);
    assert!(bind("p1/app", member("p1/app"), receipt("application")).is_err());
    let mandate = Mandate {
        decision_id: "d".into(),
        repository_id: "repo".into(),
        classes: vec![],
        area: None,
        revision_only: false,
    };
    db.tx(|tx| {
        tx.execute(
            "UPDATE runs SET repository_id='repo', mandate=?2 WHERE run_id=?1",
            params![run, json_text(&mandate)],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(bind("p1/app", member("p1/app"), receipt("role")).is_err());
    assert!(bind("p1/app", "old".into(), receipt("application")).is_err());
    let first = bind("p1/app", member("p1/app"), receipt("application")).unwrap();
    assert_eq!(
        bind("p1/app", member("p1/app"), receipt("application")).unwrap(),
        first
    );
    assert!(
        bind("p1/r", member("p1/r"), receipt("role")).is_err(),
        "one entry per symbol"
    );
}
