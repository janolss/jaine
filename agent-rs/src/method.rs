//! What JAIne adds to modelM8's own method guidance, whatever the organisation.
//!
//! modelM8 holds the method itself (`get_methodology`: naming, business objects, activities,
//! branching) and checks every proposal. This is only what it does not say: how a document is cut
//! into processes, how short a title is, and what to do when the source is silent. Nothing here
//! names an organisation, a standard or a document.

pub(crate) const METHOD: &str = "\
## Tillägg till metoden\n\
- Ett praktikdokument är sällan en process: dela upp det i detaljprocesser (till exempel olika typer av försäljning \
eller leverans), var och en med eget start och slut och 4–9 aktiviteter i källans ordning.\n\
- Titlar är korta, aldrig meningar ur källan. Process 2–4 ord (högst 5), aktivitet 3–4 ord (högst 5), affärsobjekt 1–3 ord \
(högst 5). Ingen uppräkning, parentes eller `A / B`. Detaljerna hör hemma i beskrivningen, inte i titeln.\n\
- Allt är på primärspråket: titlar, roller, system och mallar. Översätt källans termer; bara egennamn, produkter och systemnamn behåller originalet.\n\
- En symbol är ett namn. Flera roller eller system skrivs som en lista med komma, aldrig `A och B` eller `A / B` i samma namn.\n\
- Varje aktivitet följs av ett eget affärsobjekt enligt modelM8:s vägledning ovan: värdet eller leveransen som aktiviteten skapar \
och som bär information vidare. Det är aldrig aktiviteten böjd som utförd, och aldrig `Resultat av …`. Nämner källan inget, \
fråga dig vad nästa steg behöver få.\n\
- Dokument i flödet skrivs med modelM8:s egna rader, på en egen rad direkt FÖRE aktiviteten de hör till: `Mall: <namn>` för mallar, blanketter och checklistor som rollen använder som stöd (ritas nedanför aktiviteten, Is used by) och `Styrdokument: <namn>` för policyer, riktlinjer, instruktioner och rutiner som styr hur aktiviteten ska utföras (ritas ovanför, Styr). `används:` på aktivitetsraden är bara IT-system och applikationer. Ett dokument är aldrig Input eller Output. Källdokumentet självt nämns inte; det länkas till processen separat.\n\
- Ansvarig roll och system tas ur källan. Anger källan ingen roll utelämnar du rollen (aldrig `inte specificerad`).\n\
- Hitta inte på steg, roller eller system som källan inte nämner.\n";

/// The shape of an answer. The block is the prefixed text modelM8 turns into a model.
pub(crate) const BLOCK_FORMAT: &str = "\
Skriv varje detaljprocess som ett block, blocken skilda av en rad med bara `=====`. En rad per sak:\n\
=====\n\
Process: <titel>\n\
Syfte: <en mening ur källan>\n\
Källa: <filnamn> — <avsnitt>\n\
Input: <affärsobjekt>\n\
Aktivitet: <titel> — ansvarig: <roll>[, <roll>] — används: <IT-system>[, …]\n\
(före en Aktivitet: valfria rader `Mall: <namn>` och `Styrdokument: <namn>`)\n\
Output: <resultat>\n\
(varje Aktivitet följs av en egen Output; sista Output är slutresultatet)\n\
Vägval: <fråga?>\n\
Ja: Aktivitet: <titel> — ansvarig: <roll>\n\
Output: <resultat>\n\
Nej: Output: <resultat>\n\n\
Exempel (påhittat, inte källan):\n\
=====\n\
Process: Hantera kundreklamation\n\
Syfte: Ta emot, utreda och avsluta en reklamation.\n\
Källa: Reklamationsrutin.docx — Hantering\n\
Input: Kundreklamation\n\
Mall: Reklamationsmall\n\
Styrdokument: Reklamationspolicy\n\
Aktivitet: Registrera reklamation — ansvarig: Kundtjänst — används: Ärendesystem\n\
Output: Ärendeunderlag\n\
Aktivitet: Utreda orsak — ansvarig: Kvalitetsansvarig\n\
Output: Utredningsrapport\n\
Vägval: Är reklamationen befogad?\n\
Ja: Aktivitet: Genomföra åtgärd — ansvarig: Berörd avdelning\n\
Output: Åtgärdsprotokoll\n\
Nej: Output: Avslagsmeddelande\n";
