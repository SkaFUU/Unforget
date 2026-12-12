// Personen-Ansicht auf einer Datenbank durchrechnen (nur lesen): Zeit, Gruppen, erste Frage, Auffaelligkeiten.
// cargo run --release -p uf-core --example people -- <unforget.db>
use std::collections::HashSet;
use uf_core::db::Db;
use uf_core::people::People;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("Pfad zur Datenbank");
    let db = Db::open(std::path::Path::new(&path))?;
    let mut p = People::default();
    for i in 0..3 {
        p.compute(&db, i == 0)?;
        println!("Gruppieren: {:.0} ms", p.ms);
    }
    let v = p.view(&db)?;
    let named = v.groups.iter().filter(|g| g.name.is_some()).count();
    let json = serde_json::to_string(&v)?;
    println!(
        "{} Gesichter, {} Personen, {} unbenannte Gruppen, {} nicht zugeordnet, {} ignoriert, {} offen; Ansicht {} KB",
        v.face_count,
        named,
        v.groups.len() - named,
        v.unassigned.len(),
        v.ignored,
        v.pending,
        json.len() / 1024
    );
    // unbenannte Gruppen mit Vorschlag: Gesichter, auf deren Foto die vorgeschlagene Person schon ist (blk)
    let sg: Vec<_> = v.groups.iter().filter(|g| g.name.is_none() && g.suggest.is_some()).collect();
    println!(
        "{} Gruppen mit Vorschlag, {} Gesichter darin, davon {} mit vorgeschlagener Person schon auf dem Foto",
        sg.len(),
        sg.iter().map(|g| g.faces.len()).sum::<usize>(),
        sg.iter().map(|g| g.blk.len()).sum::<usize>()
    );
    for g in sg.iter().take(12) {
        let s = g.suggest.as_ref().unwrap();
        println!("  {:<6} {:>3} Gesichter  Vorschlag {} ({:.2})  blk {}", g.id, g.faces.len(), s.0, s.1, g.blk.len());
    }
    if let Some(q) = p.quiz_next(&db, &HashSet::new())? {
        println!("Frage: {} {:?} {} Gesichter (+{}), Vorschlag {:?}, andere {:?}, blk {}", q.kind, q.name, q.faces.len(), q.more, q.sugg, q.others, q.blk.len());
    }
    let a = p.anomalies(&db)?;
    println!("{} Auffaelligkeiten", a.len());
    // Schreiben: erste Frage beantworten, umbenennen, rueckgaengig (nur mit --write, aendert die Datenbank)
    if std::env::args().any(|a| a == "--write") {
        let confirmed = |p: &mut People| -> anyhow::Result<usize> {
            Ok(p.view(&db)?.groups.iter().flat_map(|g| g.faces.iter()).filter(|f| !f.auto).count())
        };
        let c0 = confirmed(&mut p)?;
        let q = p.quiz_next(&db, &HashSet::new())?.unwrap();
        let ids: Vec<i64> = q.faces.iter().map(|f| f.id).collect();
        let n = p.assign(&db, &ids, q.sugg.as_deref(), &ids[..2])?;
        let c1 = confirmed(&mut p)?;
        println!("zugeordnet {n} (2 abgewaehlt): bestaetigt {c0} -> {c1} ({:.0} ms)", p.ms);
        p.rename(&db, "P9", "Testname")?;
        assert!(p.view(&db)?.groups.iter().any(|g| g.name.as_deref() == Some("Testname")));
        p.rename(&db, "Testname", "P9")?;
        let u = p.undo(&db)?;
        let c2 = confirmed(&mut p)?;
        println!("rueckgaengig {u}: bestaetigt {c2}");
        assert_eq!(c0, c2);
    }
    Ok(())
}
