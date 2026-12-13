//! name: Музыка
//! kind: music
//! description: Поиск и скачивание музыки: zaycev.net (API) и sefon.pro (сайт), выдача обоих вместе.
//!
//! Перенос источников ElleMusic. Трек — #{id, title, artist, duration, art};
//! id с приставкой источника: "z:<id>" — zaycev, "s:<id>" — sefon.

// ---------- общее ----------

fn txt(x) {
    if x == () { "" } else { `${x}` }
}

/// "03:39" / "1:02:03" / число → секунды.
fn dur(s) {
    let t = type_of(s);
    if t == "i64" || t == "f64" { return s.to_float(); }
    if s == () { return 0.0; }
    let total = 0.0;
    for p in `${s}`.split(":") {
        let n = 0;
        try { n = parse_int(p); } catch { n = 0; }
        total = total * 60.0 + n.to_float();
    }
    total
}

/// Слить выдачи без повторов (по «исполнитель — название»).
fn merge(a, b) {
    let seen = #{};
    let out = [];
    for t in a + b {
        let k = (t.artist + " — " + t.title).to_lower();
        if seen.contains(k) { continue; }
        seen[k] = true;
        out.push(t);
    }
    out
}

fn genres() {
    [
        #{id: "pop", name: "Поп"},
        #{id: "rock", name: "Рок"},
        #{id: "rap", name: "Рэп"},
        #{id: "dance", name: "Танцевальная"},
        #{id: "electronic", name: "Электронная"},
        #{id: "shanson", name: "Шансон"},
        #{id: "alternative", name: "Альтернатива"},
        #{id: "metal", name: "Метал"},
        #{id: "classical", name: "Классика"},
        #{id: "rnb", name: "R&B"},
        #{id: "jazz", name: "Джаз"},
        #{id: "blues", name: "Блюз"},
        #{id: "indie", name: "Инди"},
        #{id: "folk", name: "Фолк"},
        #{id: "reggae", name: "Регги"},
    ]
}

// ---------- zaycev.net: неофициальный API ----------
// Авторизация: hello → auth (md5 от токена hello + ключ из приложения zaycev.net);
// токен живёт сутки. Ключ меняется с версиями приложения — при поломке взять новый.

fn zbase() { "https://api.zaycev.net/external" }

fn ztoken() {
    let t = cache_get("zaycev.token");
    if t != () { return t; }
    let hello = parse_json(http_get(zbase() + "/hello"));
    let ht = txt(hello.token);
    if ht == "" { throw "zaycev: hello без токена"; }
    let auth = parse_json(http_get(zbase() + "/auth", #{code: ht, hash: md5_hex(ht + "kmskoNkYHDnl3ol2")}));
    let tok = txt(auth.token);
    if tok == "" { throw "zaycev: auth без токена"; }
    cache_set("zaycev.token", tok, 23 * 3600);
    tok
}

/// GET с токеном; протух (401/403) — новый токен и ещё раз.
fn zget(path, q) {
    q.access_token = ztoken();
    try {
        return parse_json(http_get(zbase() + path, q));
    } catch (e) {
        let m = `${e}`;
        if !m.contains("401") && !m.contains("403") { throw e; }
    }
    cache_clear("zaycev.token");
    q.access_token = ztoken();
    parse_json(http_get(zbase() + path, q))
}

fn ztracks(v) {
    let out = [];
    if type_of(v.tracks) != "array" { return out; }
    for t in v.tracks {
        if t.id == () { continue; }
        let art = txt(t.trackImageUrl);
        if art == "" { art = txt(t.artistImageUrlSquare250); }
        out.push(#{id: "z:" + t.id, title: txt(t.track), artist: txt(t.artistName), duration: dur(t.duration), art: art});
    }
    out
}

fn zlist(cat, page) {
    if cat == "top" { ztracks(zget("/top", #{page: page})) } else { ztracks(zget("/genre", #{genre: cat, page: page})) }
}

fn zsearch(q, page) {
    ztracks(zget("/search", #{query: q, page: page}))
}

/// Ссылка на файл: скачивание, иначе поток (закрытые — "/locked").
fn zresolve(id) {
    for kind in ["download", "play"] {
        let r = zget(`/track/${id}/${kind}`, #{encoded_identifier: ""});
        let u = txt(r.url);
        if u != "" && !u.contains("/locked") { return u; }
    }
    throw "zaycev: трек закрыт правообладателем";
}

// ---------- sefon.pro: страницы сайта ----------
// Строка трека — <div class="mp3" data-mp3_id="…">; ссылки на mp3 спрятаны:
// base64, переставленный по символам data-key (каждый символ ключа с конца:
// разбить строку по нему, части в обратном порядке, склеить им же).

fn site() { "https://sefon.pro" }

fn row() { "<div class=\"mp3\" data-mp3_id=\"" }

fn unprotect(data, key) {
    let s = data;
    if s.starts_with("#") { s = s.sub_string(1); }
    let ks = [];
    for c in key.chars() { ks.push(c); }
    ks.reverse();
    for c in ks {
        let parts = s.split(c);
        parts.reverse();
        s = join(parts, c.to_string());
    }
    base64_decode(s)
}

fn stracks(html) {
    let out = [];
    for b in html_blocks(html, row()) {
        let id = before(b, "\"");
        if id == "" { continue; }
        let slug = after(before(after(b, "href=\"/artist/"), "/"), "-");
        let art = if slug == "" { "" } else { site() + "/img/artist_photos/" + slug + ".jpg" };
        out.push(#{id: "s:" + id, title: html_inner(b, "\"song_name\""), artist: html_inner(b, "\"artist_name\""), duration: dur(html_inner(b, "\"value\"")), art: art});
    }
    out
}

/// Жанр zaycev → раздел sefon.
fn sgenre(id) {
    switch id {
        "rnb" => "r_n_b",
        "folk" => "ethnic",
        _ => id,
    }
}

fn slist(cat, page) {
    if page > 1 { return []; }
    if cat == "top" { return stracks(http_get(site() + "/best/")); }
    stracks(http_get(site() + "/genres/" + sgenre(cat) + "/top/"))
}

fn ssearch(q, page) {
    if page > 1 { return []; }
    stracks(http_get(site() + "/search/", #{q: q}))
}

fn sresolve(id) {
    let html = http_get(site() + "/mp3/" + id + "/");
    let tag = html_tag(html, "b_btn download no-ajix url_protected");
    if tag != "" {
        let u = unprotect(html_attr(tag, "href"), html_attr(tag, "data-key"));
        if u.starts_with("/") { u = site() + u; }
        if u.starts_with("http") { return u; }
    }
    for b in html_blocks(html, row()) {
        if before(b, "\"") != id { continue; }
        let t = html_tag(b, "url_protected");
        let d = html_attr(t, "data-url");
        if d == "" { d = html_attr(t, "href"); }
        let u = unprotect(d, html_attr(t, "data-key"));
        if u.starts_with("http") { return u; }
    }
    throw "sefon: на странице трека нет ссылки";
}

// ---------- функции плагина ----------

fn categories() {
    [#{id: "top", name: "Топ"}] + genres()
}

/// Оба источника; упавший пропускается (ошибка — если упали оба).
fn both(z, s) {
    let a = [];
    let b = [];
    let errs = [];
    try { a = call(z); } catch (e) { errs.push(`${e}`); }
    try { b = call(s); } catch (e) { errs.push(`${e}`); }
    if a.is_empty() && b.is_empty() && errs.len() == 2 { throw join(errs, "; "); }
    merge(a, b)
}

fn list(cat, page) {
    both(|| zlist(cat, page), || slist(cat, page))
}

/// Поиск в обоих; выше — где больше слов запроса (zaycev часто отдаёт лишнее).
fn search(q, page) {
    let words = q.to_lower().split(" ");
    let ranked = [];
    for t in both(|| zsearch(q, page), || ssearch(q, page)) {
        let label = (t.artist + " " + t.title).to_lower();
        let score = 0;
        for w in words {
            if w != "" && label.contains(w) { score += 1; }
        }
        t.score = score;
        ranked.push(t);
    }
    ranked.sort(|a, b| b.score - a.score);
    ranked
}

fn resolve(id) {
    if id.starts_with("z:") { return zresolve(id.sub_string(2)); }
    if id.starts_with("s:") { return sresolve(id.sub_string(2)); }
    throw `неизвестный трек «${id}»`;
}
