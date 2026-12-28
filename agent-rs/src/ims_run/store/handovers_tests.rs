use super::*;
use crate::ims_run::AgentChoice;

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

/// A draft from flow arrows between object names and activity ids (`a…`/`b…`, one digit).
fn draft(process: &str, revision: i64, title: &str, flow: &[(&str, &str)]) -> Value {
    let is_activity = |n: &str| {
        n.len() == 2 && n.starts_with(['a', 'b']) && n.ends_with(|c: char| c.is_ascii_digit())
    };
    let quote = format!("{title} beskrivs här.");
    let sources = json!([{"id":"s1","sourceId":format!("doc-{process}"),"textVersion":digest(&quote),
        "startChar":0,"endChar":quote.chars().count(),"quote":quote}]);
    let slug = |n: &str| format!("o-{}", &digest(n)[..10]);
    let (mut activities, mut objects, mut relations) = (vec![], vec![], vec![]);
    let mut seen = BTreeSet::new();
    let id = |n: &str| {
        if is_activity(n) {
            n.to_owned()
        } else {
            slug(n)
        }
    };
    for (n, (from, to)) in flow.iter().enumerate() {
        for node in [from, to] {
            if !seen.insert(node.to_string()) {
                continue;
            }
            if is_activity(node) {
                activities.push(
                    json!({"id":node,"title":format!("Utföra {title} {node}"),"evidence":["s1"]}),
                );
            } else {
                objects.push(
                    json!({"id":slug(node),"type":"businessObject","title":node,"evidence":["s1"]}),
                );
            }
        }
        relations.push(
            json!({"id":format!("e{n}"),"type":"FLOW","from":id(from),"to":id(to),
            "evidence":["s1"]}),
        );
    }
    json!({"schemaVersion":1,"processId":process,"revision":revision,"language":"sv_SE",
        "title":title,"sources":sources,"activities":activities,"objects":objects,
        "relations":relations,"openQuestions":[]})
}

fn save(db: &Store, run: &str, epoch: i64, p: &Value) {
    let texts: BTreeMap<String, String> = list(p, "sources")
        .iter()
        .map(|s| (field(s, "sourceId").into(), field(s, "quote").into()))
        .collect();
    db.save_verified(run, epoch, p, "manifest", |id| Ok(texts[id].clone()))
        .unwrap();
}

/// Every open identity question answered the same way, as the model would.
fn identify(db: &Store, run: &str, epoch: i64) -> Identities {
    use crate::ims_run::store::catalog::Answer;
    let mut asked = 0;
    while let Some(q) = db.catalog_question(run, &BTreeSet::new()).unwrap() {
        db.judge_identity(run, epoch, &q, Answer::Same(0), "samma")
            .unwrap();
        asked += 1;
        assert!(asked < 40);
    }
    db.handover_identities(run).unwrap()
}

/// Answers every open link from the list of yes pairs. Returns the pairs asked about.
fn judge(
    db: &Store,
    run: &str,
    epoch: i64,
    ids: &Identities,
    decided: &[Decided],
    yes: &[(&str, &str)],
) -> Vec<String> {
    let mut asked = vec![];
    while let Some(q) = db
        .handover_question(run, ids, decided, &BTreeSet::new())
        .unwrap()
    {
        if let Some((gives, takes)) = q.pair.clone() {
            // A register pair or a search: say which delivery is which input, by the titles.
            let rows = |all: &Value, wanted: &str| {
                list(&json!({ "rows": all }), "rows")
                    .iter()
                    .position(|o| o["object"] == wanted)
            };
            let matches: Vec<_> = yes
                .iter()
                .filter_map(|(give, take)| {
                    Some((
                        rows(&q.input["delivers"], give)?,
                        rows(&q.input["receiver"]["receives"], take)?,
                        "yes".to_owned(),
                        "bedömt".to_owned(),
                    ))
                })
                .collect();
            assert!(!gives.is_empty() && !takes.is_empty());
            db.judge_pair(run, epoch, &q, &matches, "inget passar")
                .unwrap();
            asked.push(field(&q.input["receiver"], "process").to_owned());
            assert!(asked.len() < 40);
            continue;
        }
        let report = db.handovers(run, ids, decided).unwrap();
        let link = list(&report, "links")
            .iter()
            .find(|l| l["link"] == q.id.as_str())
            .unwrap()
            .clone();
        let pair = (field(&link, "from"), field(&link, "to"));
        let choice = if yes.contains(&pair) { "yes" } else { "no" };
        db.judge_handover(run, epoch, &q, choice, "bedömt").unwrap();
        asked.push(format!("{}>{}", pair.0, pair.1));
        assert!(asked.len() < 40);
    }
    asked
}

/// `from>to:object:status:faults` for every link.
fn lines(report: &Value) -> Vec<String> {
    list(report, "links")
        .iter()
        .map(|l| {
            let faults: Vec<&str> = list(l, "faults").iter().filter_map(Value::as_str).collect();
            format!(
                "{}>{}:{}:{}:{}",
                field(l, "from"),
                field(l, "to"),
                field(l, "object"),
                field(l, "status"),
                faults.join("+")
            )
        })
        .collect()
}

fn decided(from: &str, to: &str, object: &str) -> Decided {
    Decided {
        from: from.into(),
        to: to.into(),
        object: object.into(),
    }
}

fn hiring(db: &Store, run: &str, epoch: i64, offboarding_takes: &str) {
    save(
        db,
        run,
        epoch,
        &draft(
            "rek",
            1,
            "Rekrytera medarbetare",
            &[("Behov", "a1"), ("a1", "Anställd")],
        ),
    );
    save(
        db,
        run,
        epoch,
        &draft(
            "intro",
            1,
            "Introducera medarbetare",
            &[("Anställd", "a1"), ("a1", "Introducerad medarbetare")],
        ),
    );
    save(
        db,
        run,
        epoch,
        &draft(
            "avs",
            1,
            "Avsluta anställning",
            &[(offboarding_takes, "a1"), ("a1", "Avslutad anställning")],
        ),
    );
}

#[test]
fn hiring_gives_one_link_two_links_or_an_open_question_as_the_drafts_say() {
    // One supported link: offboarding starts from something no other flow makes.
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Uppsägning");
    let ids = identify(&db, &run, epoch);
    judge(&db, &run, epoch, &ids, &[], &[("rek", "intro")]);
    assert_eq!(
        lines(&db.handovers(&run, &ids, &[]).unwrap()),
        ["rek>intro:Anställd:accepted:"]
    );

    // Two supported links.
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Introducerad medarbetare");
    let ids = identify(&db, &run, epoch);
    judge(
        &db,
        &run,
        epoch,
        &ids,
        &[],
        &[("rek", "intro"), ("intro", "avs")],
    );
    assert_eq!(
        lines(&db.handovers(&run, &ids, &[]).unwrap()),
        [
            "intro>avs:Introducerad medarbetare:accepted:",
            "rek>intro:Anställd:accepted:"
        ]
    );

    // "Anställd" decided as introduction's result too: it takes the object, so it is not
    // forced out of it as well. The decision stays and becomes a question.
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Anställd");
    let ids = identify(&db, &run, epoch);
    let early = [decided("intro", "avs", "Anställd")];
    judge(&db, &run, epoch, &ids, &early, &[("rek", "intro")]);
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert!(
        lines(&report).contains(&"intro>avs:Anställd:open:".to_owned()),
        "{:?}",
        lines(&report)
    );
    assert_eq!(
        report["handovers"],
        json!([{"from":"rek","to":"intro","object":"Anställd"}])
    );
}

#[test]
fn several_receivers_several_senders_a_process_alone_and_the_reverse_direction() {
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    type Flow<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
    let flows: [Flow; 7] = [
        (
            "strat",
            "Ta fram IT-strategi",
            &[("Verksamhetsplan", "a1"), ("a1", "IT-strategi")],
        ),
        (
            "inv",
            "Planera investeringar",
            &[("IT-strategi", "a1"), ("a1", "Investeringsplan")],
        ),
        (
            "upp",
            "Följa upp leveranser",
            &[("IT-strategi", "a1"), ("a1", "Uppföljningsrapport")],
        ),
        (
            "webb",
            "Ta emot webbanmälan",
            &[("Webbformulär", "a1"), ("a1", "Registrerat ärende")],
        ),
        (
            "tel",
            "Ta emot telefonsamtal",
            &[("Samtal", "a1"), ("a1", "Registrerat ärende")],
        ),
        (
            "utr",
            "Utreda ärende",
            &[("Registrerat ärende", "a1"), ("a1", "Beslut")],
        ),
        (
            "lok",
            "Hantera lokaler",
            &[("Lokalbehov", "a1"), ("a1", "Lokal")],
        ),
    ];
    for (id, title, flow) in flows {
        save(&db, &run, epoch, &draft(id, 1, title, flow));
    }
    let ids = identify(&db, &run, epoch);
    // The strategy is only read by the follow-up: a shared object is not a handover.
    let yes = [("strat", "inv"), ("webb", "utr"), ("tel", "utr")];
    let asked = judge(&db, &run, epoch, &ids, &[], &yes);
    // Four pairs that share an object, and one search per receiver with an unexplained input.
    let pairs = asked.iter().filter(|a| a.contains('>')).count();
    assert_eq!((pairs, asked.len()), (4, 8), "{asked:?}");
    assert_eq!(
        lines(&db.handovers(&run, &ids, &[]).unwrap()),
        [
            "strat>inv:IT-strategi:accepted:",
            "strat>upp:IT-strategi:none:",
            "tel>utr:Registrerat ärende:accepted:",
            "webb>utr:Registrerat ärende:accepted:",
        ]
    );
    // In the register the wrong way round: nothing to match, so it is a question.
    let early = [decided("inv", "strat", "IT-strategi")];
    judge(&db, &run, epoch, &ids, &early, &[]);
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert!(lines(&report).contains(&"inv>strat:IT-strategi:open:".to_owned()));
    assert!(lines(&report).contains(&"strat>inv:IT-strategi:accepted:".to_owned()));
}

#[test]
fn a_register_pair_is_matched_across_names_and_nothing_passes_unasked() {
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    save(
        &db,
        &run,
        epoch,
        &draft(
            "rek",
            1,
            "Rekrytera medarbetare",
            &[("Behov", "a1"), ("a1", "Signerat avtal")],
        ),
    );
    save(
        &db,
        &run,
        epoch,
        &draft(
            "intro",
            1,
            "Introducera medarbetare",
            &[
                ("Anställningsbeslut", "a1"),
                ("a1", "Introducerad medarbetare"),
            ],
        ),
    );
    let ids = identify(&db, &run, epoch);
    // The register's own word for it appears nowhere in the drafts.
    let early = [decided("rek", "intro", "Anställd")];
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert_eq!(lines(&report), ["rek>intro:Anställd:unjudged:"]);
    assert_eq!(report["handovers"], json!([]));

    let asked = judge(
        &db,
        &run,
        epoch,
        &ids,
        &early,
        &[("Signerat avtal", "Anställningsbeslut")],
    );
    // The pair, and where the sender's own input comes from.
    assert_eq!(asked.len(), 2);
    let report = db.handovers(&run, &ids, &early).unwrap();
    // One handover is one business object: two names are not yet a handover.
    assert_eq!(
        lines(&report),
        ["rek>intro:Signerat avtal:open:named-differently+two-different-objects"]
    );
    // The receiver's draft takes the delivery's name, and the two are one in the catalog.
    let link = report["links"][0].clone();
    let renamed = draft(
        "intro",
        2,
        "Introducera medarbetare",
        &[("Signerat avtal", "a1"), ("a1", "Introducerad medarbetare")],
    );
    save(&db, &run, epoch, &renamed);
    let ids = identify(&db, &run, epoch);
    // The new draft is a new question; here it is answered the same way.
    judge(
        &db,
        &run,
        epoch,
        &ids,
        &early,
        &[("Signerat avtal", "Signerat avtal")],
    );
    let ids = db.handover_identities(&run).unwrap();
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert!(!link["toKey"].is_null());
    assert_eq!(lines(&report), ["rek>intro:Signerat avtal:accepted:"]);
    assert_eq!(
        report["handovers"],
        json!([{"from":"rek","to":"intro","object":"Signerat avtal"}])
    );
    assert!(judge(&db, &run, epoch, &ids, &early, &[]).is_empty());
}

#[test]
fn unchanged_pairs_are_not_asked_again_and_a_failed_recheck_removes_nothing() {
    let dir = std::env::temp_dir().join(format!("jaine-handovers-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("runs.sqlite3");
    let db = Store::open(&path).unwrap();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Introducerad medarbetare");
    let ids = identify(&db, &run, epoch);
    let yes = [("rek", "intro"), ("intro", "avs")];
    // Two links, and one search for the input nothing explains.
    assert_eq!(judge(&db, &run, epoch, &ids, &[], &yes).len(), 3);
    drop(db);

    let db = Store::open(&path).unwrap();
    assert!(judge(&db, &run, epoch, &ids, &[], &yes).is_empty());

    // Offboarding is drafted anew with another activity. Only its link is in question, and it
    // stays listed while nobody has answered.
    let changed = draft(
        "avs",
        2,
        "Avsluta anställning",
        &[
            ("Introducerad medarbetare", "b1"),
            ("b1", "Avslutad anställning"),
        ],
    );
    save(&db, &run, epoch, &changed);
    let ids = identify(&db, &run, epoch);
    let report = db.handovers(&run, &ids, &[]).unwrap();
    assert_eq!(
        lines(&report),
        [
            "intro>avs:Introducerad medarbetare:recheck:",
            "rek>intro:Anställd:accepted:"
        ]
    );
    assert_eq!(list(&report, "handovers").len(), 2);
    // Also the search that may name what offboarding now delivers.
    assert_eq!(
        judge(&db, &run, epoch, &ids, &[], &yes),
        ["Rekrytera medarbetare", "intro>avs"]
    );
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_user_decides_and_a_model_that_lacks_a_handover_leaves_a_finding() {
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Introducerad medarbetare");
    let ids = identify(&db, &run, epoch);
    let early = [decided("rek", "intro", "Anställd")];
    judge(
        &db,
        &run,
        epoch,
        &ids,
        &early,
        &[("Anställd", "Anställd"), ("intro", "avs")],
    );
    let report = db.handovers(&run, &ids, &early).unwrap();
    let link = list(&report, "links")
        .iter()
        .find(|l| l["from"] == "intro")
        .unwrap()
        .clone();
    db.decide_handover(
        &run,
        epoch,
        &ids,
        &early,
        field(&link, "link"),
        "no",
        "Användaren säger nej",
    )
    .unwrap();
    db.note_handover_finding(&run, epoch, "intro", true, "Anställd", "model-1")
        .unwrap();
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert_eq!(
        lines(&report),
        [
            "intro>avs:Introducerad medarbetare:none:",
            "rek>intro:Anställd:accepted:"
        ]
    );
    assert_eq!(
        report["readBackFindings"],
        json!([{"code":"missing-in-model","process":"intro","side":"takes","object":"Anställd",
            "modelId":"model-1"}])
    );
}

#[test]
fn two_things_with_one_name_are_no_handover_and_a_named_receiver_is_a_question() {
    let card = |id: &str, title: &str, takes: Value, gives: Value| {
        json!({"processId":id,"title":title,"names":[title],"language":"sv_SE","revision":1,
            "takes":takes,"gives":gives})
    };
    let object = |id: &str, name: &str, quote: &str| {
        json!({"id":id,"title":name,"names":[name],"quotes":[quote],"activities":[],
            "conditional":false,"final":true})
    };
    let cards = [
        card(
            "kurs",
            "Hantera kurser",
            json!([]),
            json!([object("o1", "Anmälan", "Anmälan sparas.")]),
        ),
        card(
            "inc",
            "Hantera incidenter",
            json!([object("o2", "Anmälan", "Anmälan.")]),
            json!([]),
        ),
        card(
            "lev",
            "Leverera tjänster",
            json!([]),
            json!([object(
                "o3",
                "Underlag",
                "Underlaget lämnas till Hantera incidenter."
            )]),
        ),
    ];
    let mut ids = Identities::default();
    ids.entry.insert("kurs/o1".into(), "one".into());
    ids.entry.insert("inc/o2".into(), "two".into());
    let found = candidates(&cards, &ids, &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].from.as_str(), found[0].to.as_str()),
        ("lev", "inc")
    );
    assert_eq!(found[0].faults, ["receiver-has-no-such-input"]);
}

#[test]
fn the_shared_cases_give_the_verdict_modelm8_gives() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/ims_run/ims-handover.cases.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let flow = |side: &str| {
            list(case, side)
                .iter()
                .map(|e| (e[0].as_str().unwrap(), e[1].as_str().unwrap()))
                .collect::<Vec<_>>()
        };
        let cards = [
            card(&draft("s", 1, "Avsändande process", &flow("sender"))),
            card(&draft("r", 1, "Mottagande process", &flow("receiver"))),
        ];
        let mut ids = Identities::default();
        for card in &cards {
            for object in list(card, "takes").iter().chain(list(card, "gives")) {
                let key = format!("{}/{}", field(card, "processId"), field(object, "id"));
                ids.entry.insert(key, field(object, "title").to_owned());
            }
        }
        let object = field(case, "object");
        let link = Link {
            id: "l".into(),
            from: "s".into(),
            to: "r".into(),
            object: object.into(),
            give: find(Some(&cards[0]), "gives", object).cloned(),
            take: find(Some(&cards[1]), "takes", object).cloned(),
            basis: BTreeSet::from(["register"]),
            faults: vec![],
        };
        let found = if link.pair() {
            // Neither side carries the object: the two drafts have no handover of it.
            vec!["sender-does-not-make-it", "receiver-has-no-such-input"]
        } else {
            faults(&link, Some(&&cards[0]), Some(&&cards[1]), &ids)
        };
        assert_eq!(json!(found), case["faults"], "{}", case["name"]);
    }
}

#[test]
fn a_handover_to_a_process_without_a_draft_waits_and_is_no_problem() {
    let db = Store::open_memory();
    let (run, epoch) = start(&db);
    hiring(&db, &run, epoch, "Uppsägning");
    let ids = identify(&db, &run, epoch);
    let early = [decided("rek", "senare", "Anställd")];
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert!(lines(&report).contains(&"rek>senare:Anställd:waiting:not-drafted".to_owned()));
    // A draft with activities and no business objects says nothing either.
    save(&db, &run, epoch, &draft("tom", 1, "Tomt förslag", &[]));
    let early = [decided("rek", "tom", "Anställd")];
    let report = db.handovers(&run, &ids, &early).unwrap();
    assert!(lines(&report).contains(&"rek>tom:Anställd:waiting:draft-has-no-flow".to_owned()));
}
