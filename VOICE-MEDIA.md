# Contract pentru comenzi vocale locale Jellyfin (fix 0.5.1, în review)

Acest contract nu instalează comenzi HA și nu schimbă SpeechToPhrase, serverul Jellyfin,
autoplay sau autentificarea. Add-on necesar pentru semantica de mai jos: **0.5.1**; integrare HACS: **0.4.0**.
Versiunile sunt pregătite pe ramura PR, nu publicate ca release.

## Sincronizare numai prin GET

Folosește tokenul existent al bridge-ului în `Authorization: Bearer …`.
Ambele rute verifică aceeași autentificare ca API-ul existent. POST către aceste
rute primește HTTP 405. Tokenul Jellyfin nu este inclus în răspunsuri.

- `GET /jellyfin/catalog?user_id=<JellyfinUserId>`
  - Numai `Movie` și `Series` accesibile utilizatorului indicat; niciun acces la TV.
  - Parcurge toate paginile înainte de răspuns; fără rezultate parțiale „complete”.
  - Răspuns: `{ok:true, message:"Jellyfin catalog", complete:true, count:N, items:[…]}`.
  - Un element: `{item_id:"…", name:"…", media_type:"Movie"|"Series", year:2009|null}`.
  - Nu exportă fișiere/căi, chei, ProviderIds sau UserData/progres.
- `GET /jellyfin/resolve?user_id=<id>&show=<titlu>&media_type=Movie`
  - `media_type` este opțional; numai valorile exacte `Movie` sau `Series`.
  - `item_id` opțional are prioritate asupra titlului, dar este verificat în același
    catalog și în tipul autorizat. Un ID absent/incompatibil nu cade pe căutare textuală.
  - Rezultate HTTP 200, `ok:true`:
    - `status:"resolved", item:{…}, choices:[]`;
    - `status:"ambiguous", choices:[{…},…]`;
    - `status:"not_found", choices:[]`.
  - Ambiguitatea/lipsa rezultatului sunt răspunsuri de conversație, nu erori tehnice.

Comparația normalizează literele mici și separă punctuația/spațiile. Întâi se caută
titlul normalizat exact în tipurile permise. Dacă nu există niciun exact, se caută
secvența contiguă de cuvinte întregi. Se acceptă numai un candidat unic. Nu există
fuzzy matching, prefix de cuvânt sau alegerea „primului serial”. Titluri duplicate,
inclusiv variante cu același nume, cer clarificare prin ID.

Exemple: `avatar` alege filmul `Avatar` dacă acesta este singurul exact; nu este
ambiguu doar pentru că există și `Avatar: The Last Airbender`. Cu `media_type=Series`,
același text poate identifica unic serialul. Două titluri exacte `Avatar` sau două
titluri parțiale `Avatar One`/`Avatar Two`, fără un exact, cer clarificare.

Limite: maximum 10.000 înregistrări parcurse; metadate conflictuale, paginare fără
progres sau total incomplet produc eroare fără redare. Biblioteca nu este un snapshot
tranzacțional: între citire și redare pot exista schimbări pe server.

## Redare compatibilă cu API-ul existent

`POST /watch` pornește TV/aplicația **numai după** identificarea unică.
`POST /jellyfin/play` nu pornește aplicația. Parametrii pot fi query sau JSON:

```json
{
  "show": "avatar",
  "media_type": "Movie",
  "item_id": "id-din-catalog",
  "user_id": "utilizator-jellyfin",
  "mode": "resume"
}
```

- `show` poate lipsi când există `item_id`.
- `user_id` este recomandat în comenzile generate: permite preflight GET-only când
  aplicația TV este închisă. După pornire, utilizatorul sesiunii TV trebuie să fie
  același; altfel nu se trimite comanda de redare.
- Fără `user_id`, se folosește sesiunea TV deja autentificată. Dacă nu există,
  cererea se oprește înainte de pornire (limitare intenționată de siguranță față de
  vechiul cold-start). Nu se ghicește utilizatorul și nu se alege un client non-TV.
- Pentru **seriale**, `mode` omis are acum aceeași intenție ca `mode:resume`:
  fără episod explicit, preferă sesiunea TV a aceluiași utilizator care redă serialul,
  apoi Continue Watching cu progres explicit valid (inclusiv zero), apoi Next Up valid,
  apoi **primul episod regulat în ordine numerică sezon/episod la ticks zero**.
  Un episod Continue Watching cu zero explicit rămâne același episod; nu este sărit
  prin fallback la Next Up. Fallback-ul după liste Resume/Next Up valide și goale
  ignoră istoricul watched/unplayed, chiar dacă serialul a fost început sau terminat.
  Nu caută primul nevizionat. Metadata de identitate/ordine/paginare rămâne obligatorie;
  progresul necunoscut dintr-un candidat Resume/Next Up nu este o listă goală.
- Dacă serialul rulează deja, răspunsul este `status:"already_playing"` și
  `episode_id`; nu se trimite PlayNow și nu se schimbă poziția/coada. Dacă aceeași
  sesiune este în pauză, se trimite numai `POST /Sessions/{id}/Playing/Unpause`,
  păstrând poziția reală și coada, cu răspuns `status:"playing"`. Nu se folosește
  sesiunea altui client/serial/utilizator; schimbarea utilizatorului TV este refuzată.
- `mode:start` forțează resetul: trimite `startPositionTicks=0`, chiar dacă există continuare.
  Pentru serial fără episod alege primul regulat (din sezonul explicit, dacă există),
  ignorând current/Continue Watching/Next Up. Cu `season` și `episode` alege exact
  coordonatele cerute, chiar dacă serverul întoarce și alte sezoane.
- Un episod explicit nu folosește current sau Next Up. Fără `mode:start` poate
  relua ticks pentru același episod; orice episod explicit cere și sezon explicit
  (numerele episoadelor se repetă între sezoane). Mai multe episoade eligibile Continue Watching sunt refuzate
  ca ambigue în loc de alegerea primului rezultat.
- `season` și `episode` restrâng selecția și sunt întregi pozitivi, numai pentru seriale.
  Specialele (sezon/episod 0), episoadele missing/virtual și ordonările conflictuale
  nu devin ținte implicite. Paginarea se termină înainte de alegere.
- Pentru **filme**, `mode` omis și `mode:resume` caută Continue Watching în
  `/UserItems/Resume` pentru utilizatorul și Movie ID-ul selectat. Un candidat valid
  păstrează ticks (inclusiv zero explicit); dacă lipsește, progresul explicit valid
  din catalog este folosit: pozitiv reia, zero începe. Dacă niciuna din surse nu
  stabilește progres valid, refuză înainte de launch; absența progresului nu devine zero.
  Un candidat Resume invalid/ambiguu este refuzat chiar dacă în catalog există zero.
  `mode:start` ocolește Resume și trimite explicit zero. **Next Up nu se aplică filmelor.**
  Protecția current-matching/Unpause existentă este pentru seriale; acest fix nu
  introduce un no-op pentru un film deja în redare.
- Resume cere `PlaybackPositionTicks` întreg nenegativ explicit; pentru episoade
  cere și `Played` boolean explicit. Lipsă/null, tip greșit, valori negative sau
  fracționare sunt refuzate înainte de launch/POST. Un candidat Continue Watching
  invalid nu este sărit spre Next Up; Next Up necunoscut nu devine „nevizionat”.
  Zero explicit este valid. După Resume/Next Up goale pentru seriale, istoricul nu
  este folosit pentru alegere și poate lipsi; aceasta nu relaxează validarea candidaților.
  Catalogul și paginile de episoade cer deja `enableUserData=true`.
- Rezultat comandă acceptată: `ok:true, status:"playing", message:"…", item:{…}, choices:[]`.
  `playing` confirmă acceptarea comenzii HTTP, nu verifică redarea efectivă sau progresul
  pe TV. Mesajele istorice de succes nu reprezintă o confirmare live; verificarea
  end-to-end rămâne manuală. `already_playing` reflectă sesiunea citită la preflight.
  `already_playing` este tot succes, nu eroare, inclusiv în wrapperul legacy.
- Generatorul vocal trebuie să omită `mode` sau să trimită `resume` pentru
  „pornește <titlu>”; să trimită `start` **numai** la cerere explicită de început.
  Schema HTTP/HA nu adaugă parametri și nu impune implicit `start`.
- `ambiguous` sau `not_found` întorc același contract ca resolve, fără wake, launch
  sau POST Jellyfin. Nici integrarea HA nu face refresh TV pentru aceste rezultate.
- Erorile de configurare/transport/metadate rămân `ok:false` (HTTP 500); numerele
  invalide sunt HTTP 400. Nu sunt convertite în „am pornit”.

Filmele rămân singleton. Episoadele păstrează fixul 0.4.3: episodul ales plus următorul
episod regulat distinct, fără extinderea singleton; ultimul episod fără succesor
este refuzat. `play_sitcom` și `/watch/sitcom` își păstrează politica și interfața.
`launch_app(app="jellyfin")` / „pornește jellyfin” rămân separate și nemodificate.

## Serviciu Home Assistant

Numele existent **`tv_launcher_bridge.play_show`** rămâne valabil pentru filme și
seriale, cu câmpurile vechi `show`, `season`, `episode`, `turn_on`, `config_entry_id`.
Câmpuri noi opționale: `media_type`, `item_id`, `user_id`, `mode`.

```yaml
action: tv_launcher_bridge.play_show
data:
  config_entry_id: ID_INTEGRARE
  show: Avatar
  media_type: Movie
  item_id: ID_FILM
  user_id: ID_UTILIZATOR_JELLYFIN
  mode: resume
  turn_on: true
response_variable: media_result
```

Răspunsul serviciului este împachetat ca înainte:
`media_result.results[config_entry_id]`. Folosește `status`, `message` și `choices`
pentru clarificare vorbită în română; nu transforma ambiguitatea în eroare vocală.
Nu crea automat aliasul `avatar` pentru două ținte diferite: păstrează clarificarea
ori folosește formulări distincte „filmul avatar” / „serialul avatar”.

Client Python: `BridgeApi.media_catalog(user_id)`,
`BridgeApi.resolve_media(show,user_id,media_type=…,item_id=…)`, plus noile argumente
keyword-only pentru `watch` și `jellyfin_play`. Nu se adaugă servicii HA de metadate;
sincronizarea folosește rutele GET de mai sus prin conexiunea existentă a bridge-ului.
Integrarea trebuie actualizată prin HACS/Marketplace și reîncărcată/restartată pentru
noile câmpuri; actualizarea exclusivă a add-on-ului nu schimbă schema HA încărcată.

## Compatibilitate și rollout (după review/merge, separat)

1. Actualizează mai întâi App/add-on la **0.5.1**. Păstrează tokenul și configurarea
   existente; nu este necesară migrarea autentificării. Nu activa noile comenzi încă.
2. Actualizează separat integrarea prin Marketplace/HACS la **0.4.0**, apoi
   restartează Home Assistant pentru încărcarea schemei noi. Dacă integrarea 0.4.0
   este deja instalată, fixul 0.5.1 nu necesită alt update de integrare sau restart HA.
   Pentru integrările mai vechi, actualizarea numai a App-ului nu expune câmpurile în HA; backend-ul vechi nu garantează interpretarea
   noilor câmpuri, deci nu folosi integrarea nouă pentru comenzi vocale tipizate
   până când App-ul nu este actualizat.
3. Sincronizează catalogul GET cu `user_id` explicit, apoi generează aliasurile local.
   Catalogul personal, ID-urile reale și YAML-ul generat nu se publică în repository.
4. Verifică manual schema serviciului, clarificarea și redarea pe configurația reală.
   Acest PR nu instalează, nu publică release și nu verifică redarea live.

Apelurile existente `play_show(show=…)` rămân acceptate, dar selecția sigură este
intenționat mai strictă: titlurile ambigue nu mai aleg primul rezultat, serialele
fără `mode` reiau în loc să reseteze, episodul explicit cere sezon, iar cold-start
fără `user_id` cere deja o sesiune TV autentificată. `play_sitcom` și `launch_app`
rămân neschimbate. Contractele noi de catalog/resolve nu există pe App 0.4.3.

## Verificări locale

```sh
cd tv_launcher_bridge
cargo test --locked --no-default-features --bin tv-bridge-addon
cargo build --locked --no-default-features --bin tv-bridge-addon
cd ..
python -m pip install -r tests/requirements.txt
python -m pytest tests/test_voice_media.py -q
```

Rust folosește servere HTTP sintetice pe loopback pentru rezolvare, catalog,
autentificare, resume și coada scurtă. Python execută clientul HTTP real și schema
Voluptuous/metoda coordinator extrase din integrare, verifică compilarea tuturor
fișierelor Python și identitatea celor două copii. Acesta nu este un test de boot
Home Assistant și nu reprezintă verificare live pe TV/Jellyfin.
