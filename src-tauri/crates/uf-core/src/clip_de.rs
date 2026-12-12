// Inhaltssuche auf Deutsch: SigLIP 2 versteht deutsche Einzelwoerter schlechter als englische (an den Store-Testfotos
// gemessen: „vogel“ 0,091 gegen „bird“ 0,112 bei einer Schwelle um 0,10 – also kein Treffer). Fuer Alltagsbegriffe
// uebersetzt Unforget den Suchtext deshalb Wort fuer Wort ins Englische (Mehrzahl und Umlaute eingeschlossen) und
// sucht mit beiden zusammen (englisch staerker gewichtet, clip::Text::embed_query). Unbekannte Woerter bleiben, wie
// sie sind; englische Suchtexte aendern sich nicht.

/// Deutsch -> Englisch, Grundform klein geschrieben
const WORDS: &[(&str, &str)] = &[
    // Tiere
    ("vogel", "bird"), ("hund", "dog"), ("katze", "cat"), ("pferd", "horse"), ("kuh", "cow"), ("rind", "cattle"), ("schaf", "sheep"),
    ("ziege", "goat"), ("schwein", "pig"), ("huhn", "chicken"), ("hahn", "rooster"), ("ente", "duck"), ("gans", "goose"), ("schwan", "swan"),
    ("taube", "pigeon"), ("adler", "eagle"), ("fischadler", "osprey"), ("falke", "falcon"), ("eule", "owl"), ("möwe", "seagull"), ("storch", "stork"),
    ("reiher", "heron"), ("papagei", "parrot"), ("pinguin", "penguin"), ("fisch", "fish"), ("hai", "shark"), ("wal", "whale"), ("delfin", "dolphin"),
    ("robbe", "seal"), ("schildkröte", "turtle"), ("frosch", "frog"), ("schlange", "snake"), ("eidechse", "lizard"), ("krokodil", "crocodile"),
    ("alligator", "alligator"), ("bär", "bear"), ("wolf", "wolf"), ("fuchs", "fox"), ("hase", "hare"), ("kaninchen", "rabbit"), ("hirsch", "deer"),
    ("reh", "deer"), ("eichhörnchen", "squirrel"), ("maus", "mouse"), ("igel", "hedgehog"), ("affe", "monkey"), ("elefant", "elephant"),
    ("giraffe", "giraffe"), ("löwe", "lion"), ("tiger", "tiger"), ("zebra", "zebra"), ("kamel", "camel"), ("esel", "donkey"), ("lama", "llama"),
    ("schmetterling", "butterfly"), ("biene", "bee"), ("käfer", "beetle"), ("spinne", "spider"), ("insekt", "insect"), ("tier", "animal"),
    ("haustier", "pet"), ("welpe", "puppy"), ("kätzchen", "kitten"), ("fohlen", "foal"), ("kalb", "calf"),
    // Natur, Landschaft, Wetter
    ("baum", "tree"), ("wald", "forest"), ("blume", "flower"), ("blüte", "blossom"), ("rose", "rose"), ("tulpe", "tulip"), ("sonnenblume", "sunflower"),
    ("gras", "grass"), ("wiese", "meadow"), ("feld", "field"), ("acker", "farm field"), ("getreide", "grain field"), ("weizen", "wheat"),
    ("mais", "corn"), ("garten", "garden"), ("park", "park"), ("berg", "mountain"), ("gebirge", "mountains"), ("hügel", "hill"), ("tal", "valley"),
    ("fels", "rock"), ("felsen", "rocks"), ("stein", "stone"), ("höhle", "cave"), ("vulkan", "volcano"), ("gletscher", "glacier"), ("eis", "ice"),
    ("schnee", "snow"), ("see", "lake"), ("teich", "pond"), ("fluss", "river"), ("bach", "stream"), ("wasserfall", "waterfall"), ("meer", "sea"),
    ("ozean", "ocean"), ("strand", "beach"), ("küste", "coast"), ("welle", "wave"), ("insel", "island"), ("wüste", "desert"), ("sand", "sand"),
    ("himmel", "sky"), ("wolke", "cloud"), ("sonne", "sun"), ("mond", "moon"), ("stern", "star"), ("sterne", "stars"), ("regenbogen", "rainbow"),
    ("regen", "rain"), ("gewitter", "thunderstorm"), ("blitz", "lightning"), ("nebel", "fog"), ("sturm", "storm"),
    ("sonnenuntergang", "sunset"), ("sonnenaufgang", "sunrise"), ("nacht", "night"), ("erde", "earth"), ("planet", "planet"), ("weltraum", "space"),
    ("mondlandschaft", "lunar landscape"), ("landschaft", "landscape"), ("natur", "nature"), ("frühling", "spring"), ("sommer", "summer"),
    ("herbst", "autumn"), ("winter", "winter"), ("laub", "autumn leaves"), ("blatt", "leaf"), ("pilz", "mushroom"),
    // Orte, Gebäude
    ("haus", "house"), ("gebäude", "building"), ("kirche", "church"), ("dom", "cathedral"), ("burg", "castle"), ("schloss", "castle"),
    ("turm", "tower"), ("brücke", "bridge"), ("stadt", "city"), ("dorf", "village"), ("straße", "street"), ("weg", "path"), ("platz", "square"),
    ("hafen", "harbor"), ("bahnhof", "train station"), ("flughafen", "airport"), ("bauernhof", "farm"), ("stall", "barn"), ("scheune", "barn"),
    ("küche", "kitchen"), ("wohnzimmer", "living room"), ("schlafzimmer", "bedroom"), ("bad", "bathroom"), ("zimmer", "room"), ("fenster", "window"),
    ("tür", "door"), ("dach", "roof"), ("zaun", "fence"), ("mauer", "wall"), ("denkmal", "monument"), ("museum", "museum"), ("schule", "school"),
    ("restaurant", "restaurant"), ("hotel", "hotel"), ("zelt", "tent"), ("campingplatz", "campsite"), ("spielplatz", "playground"), ("stadion", "stadium"),
    // Fahrzeuge
    ("auto", "car"), ("wagen", "car"), ("lkw", "truck"), ("lastwagen", "truck"), ("traktor", "tractor"), ("mähdrescher", "combine harvester"),
    ("bagger", "excavator"), ("bus", "bus"), ("zug", "train"), ("straßenbahn", "tram"), ("fahrrad", "bicycle"), ("rad", "bicycle"),
    ("motorrad", "motorcycle"), ("roller", "scooter"), ("boot", "boat"), ("schiff", "ship"), ("segelboot", "sailboat"), ("flugzeug", "airplane"),
    ("hubschrauber", "helicopter"), ("rakete", "rocket"), ("anhänger", "trailer"), ("wohnmobil", "camper van"), ("kinderwagen", "stroller"),
    // Menschen, Anlässe
    ("mensch", "person"), ("menschen", "people"), ("leute", "people"), ("mann", "man"), ("frau", "woman"), ("kind", "child"), ("kinder", "children"),
    ("baby", "baby"), ("junge", "boy"), ("mädchen", "girl"), ("familie", "family"), ("gruppe", "group of people"), ("gesicht", "face"),
    ("selfie", "selfie"), ("porträt", "portrait"), ("hochzeit", "wedding"), ("braut", "bride"), ("geburtstag", "birthday"), ("party", "party"),
    ("feier", "celebration"), ("fest", "festival"), ("weihnachten", "christmas"), ("weihnachtsbaum", "christmas tree"), ("ostern", "easter"),
    ("silvester", "new year's eve"), ("feuerwerk", "fireworks"), ("konzert", "concert"), ("taufe", "baptism"), ("urlaub", "vacation"),
    ("ausflug", "trip"), ("wanderung", "hiking"), ("sport", "sports"), ("fußball", "soccer"), ("schwimmen", "swimming"), ("ski", "skiing"),
    ("skifahren", "skiing"), ("schlitten", "sled"), ("schneemann", "snowman"), ("spiel", "game"), ("tanz", "dance"),
    // Essen, Trinken
    ("essen", "food"), ("kuchen", "cake"), ("torte", "cake"), ("geburtstagstorte", "birthday cake"), ("geburtstagskuchen", "birthday cake"),
    ("brot", "bread"), ("pizza", "pizza"), ("nudeln", "pasta"), ("salat", "salad"), ("obst", "fruit"), ("apfel", "apple"), ("birne", "pear"),
    ("banane", "banana"), ("erdbeere", "strawberry"), ("kirsche", "cherry"), ("traube", "grapes"), ("gemüse", "vegetables"), ("kartoffel", "potato"),
    ("tomate", "tomato"), ("fleisch", "meat"), ("wurst", "sausage"), ("grill", "barbecue"), ("eiscreme", "ice cream"), ("kaffee", "coffee"),
    ("tee", "tea"), ("bier", "beer"), ("wein", "wine"), ("getränk", "drink"), ("frühstück", "breakfast"),
    // Dinge
    ("tisch", "table"), ("stuhl", "chair"), ("sofa", "sofa"), ("bett", "bed"), ("lampe", "lamp"), ("buch", "book"), ("zeitung", "newspaper"),
    ("dokument", "document"), ("rechnung", "invoice"), ("brief", "letter"), ("schild", "sign"), ("karte", "map"), ("uhr", "clock"),
    ("handy", "phone"), ("telefon", "phone"), ("computer", "computer"), ("bildschirm", "screen"), ("fernseher", "television"), ("kamera", "camera"),
    ("spielzeug", "toy"), ("ball", "ball"), ("puppe", "doll"), ("teddy", "teddy bear"), ("geschenk", "gift"), ("kerze", "candle"),
    ("ballon", "balloon"), ("luftballon", "balloon"), ("flagge", "flag"), ("fahne", "flag"), ("kleid", "dress"), ("schuh", "shoe"), ("hut", "hat"),
    ("brille", "glasses"), ("tasche", "bag"), ("koffer", "suitcase"), ("werkzeug", "tools"), ("maschine", "machine"), ("holz", "wood"),
    ("feuer", "fire"), ("lagerfeuer", "campfire"), ("wasser", "water"), ("brunnen", "fountain"), ("statue", "statue"), ("bild", "picture"),
    ("gemälde", "painting"), ("zeichnung", "drawing"), ("text", "text"), ("screenshot", "screenshot"),
    // Farben und Eigenschaften
    ("rot", "red"), ("blau", "blue"), ("grün", "green"), ("gelb", "yellow"), ("schwarz", "black"), ("weiß", "white"), ("braun", "brown"),
    ("grau", "gray"), ("rosa", "pink"), ("lila", "purple"), ("violett", "purple"), ("orange", "orange"), ("bunt", "colorful"), ("golden", "golden"),
    ("groß", "big"), ("klein", "small"), ("alt", "old"), ("neu", "new"), ("nass", "wet"), ("dunkel", "dark"), ("hell", "bright"),
    ("verschneit", "snowy"), ("sonnig", "sunny"),
    // kleine Woerter
    ("mit", "with"), ("im", "in the"), ("in", "in"), ("am", "at the"), ("auf", "on"), ("und", "and"), ("vor", "in front of"), ("unter", "under"),
    ("der", "the"), ("die", "the"), ("das", "the"), ("ein", "a"), ("eine", "a"), ("einem", "a"), ("einer", "a"),
];

fn lookup(w: &str) -> Option<&'static str> {
    WORDS.iter().find(|(d, _)| *d == w).map(|(_, e)| *e)
}

/// Umlaute zurueck (Voegel -> Vogel) fuer die Mehrzahl
fn deumlaut(w: &str) -> String {
    w.replace('ä', "a").replace('ö', "o").replace('ü', "u")
}

/// Ein Wort uebersetzen: Grundform, sonst Mehrzahl-/Beugungsendungen ab (-en, -n, -e, -er, -s), auch mit Umlaut
fn word(w: &str) -> Option<&'static str> {
    if let Some(e) = lookup(w) {
        return Some(e);
    }
    for suf in ["en", "er", "es", "em", "n", "e", "s"] {
        if let Some(stem) = w.strip_suffix(suf) {
            if stem.chars().count() < 3 {
                continue;
            }
            if let Some(e) = lookup(stem).or_else(|| lookup(&deumlaut(stem))) {
                return Some(e);
            }
        }
    }
    lookup(&deumlaut(w))
}

/// Englische Fassung eines (deutschen) Suchtexts – nur wenn mindestens ein Inhaltswort bekannt ist; sonst None
/// (dann sucht Unforget wie bisher nur mit dem Originaltext)
pub fn translate(q: &str) -> Option<String> {
    let lower = q.trim().to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != 'ß').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return None;
    }
    let small = ["mit", "im", "in", "am", "auf", "und", "vor", "unter", "der", "die", "das", "ein", "eine", "einem", "einer"];
    let mut known = false;
    let mut out = vec![];
    for w in &words {
        match word(w) {
            Some(e) => {
                if !small.contains(w) && e != *w {
                    known = true;
                }
                out.push(e.to_string());
            }
            None => out.push(w.to_string()),
        }
    }
    known.then(|| out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uebersetzt() {
        assert_eq!(translate("Vogel").as_deref(), Some("bird"));
        assert_eq!(translate("Vögel").as_deref(), Some("bird"));
        assert_eq!(translate("Hunde").as_deref(), Some("dog"));
        assert_eq!(translate("rotes Auto").as_deref(), Some("red car"));
        assert_eq!(translate("Kinder am Strand").as_deref(), Some("children at the beach"));
        assert_eq!(translate("Sonnenuntergang").as_deref(), Some("sunset"));
        // englisch, unbekannt oder nur kleine Woerter: wie bisher
        assert_eq!(translate("bird"), None);
        assert_eq!(translate("Xyzzy"), None);
        assert_eq!(translate("alligator"), None);
        assert_eq!(translate("und"), None);
    }
}
