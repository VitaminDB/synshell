use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde_json::Value;
use synshell_tr::t;

const FEAT_SECURE_CORE: u64 = 1;
const FEAT_TOR: u64 = 2;
const FEAT_P2P: u64 = 4;
const FEAT_IPV6: u64 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonServer {
    pub name: String,
    pub entry_country: String,
    pub exit_country: String,
    pub city: String,
    pub load: u8,
    pub tier: u8,
    pub p2p: bool,
    pub secure_core: bool,
    pub tor: bool,
    pub ipv6: bool,
    pub exit_ip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonCity {
    pub name: String,
    pub display_name: String,
    pub server_count: usize,
    pub min_load: u8,
    pub p2p: bool,
    pub secure_core: bool,
    pub tor: bool,
    pub servers: Vec<ProtonServer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonCountry {
    pub code: String,
    pub name: String,
    pub server_count: usize,
    pub min_load: u8,
    pub p2p: bool,
    pub secure_core: bool,
    pub tor: bool,
    pub free: bool,
    pub cities: Vec<ProtonCity>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProtonCatalog {
    pub countries: Vec<ProtonCountry>,
    pub by_server: HashMap<String, ProtonServer>,
}

static CACHE: Mutex<Option<(SystemTime, Arc<ProtonCatalog>)>> = Mutex::new(None);

pub fn cache_dir() -> PathBuf {
    if let Some(xc) = std::env::var_os("XDG_CACHE_HOME") {
        let p = PathBuf::from(xc).join("Proton").join("VPN");
        if p.exists() {
            return p;
        }
    }
    if let Some(h) = std::env::var_os("HOME") {
        return PathBuf::from(h).join(".cache").join("Proton").join("VPN");
    }
    PathBuf::from("/tmp/Proton/VPN")
}

fn load_city_translations(dir: &Path) -> HashMap<(String, String), String> {
    let mut out = HashMap::new();
    let lang = std::env::var("LC_MESSAGES")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let short = lang.split(['_', '.', '@']).next().unwrap_or("").to_ascii_lowercase();
    let mut files = Vec::new();
    if !short.is_empty() {
        files.push(dir.join(format!("location_names_{short}.json")));
    }
    files.push(dir.join("location_names_ru.json"));
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        if let Some(cities) = v.get("Cities").and_then(Value::as_object) {
            for (cc, map) in cities {
                if let Some(obj) = map.as_object() {
                    for (en, loc) in obj {
                        if let Some(s) = loc.as_str().filter(|s| !s.is_empty()) {
                            out.entry((cc.to_ascii_uppercase(), en.clone())).or_insert_with(|| s.to_string());
                        }
                    }
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

pub fn country_name(code: &str) -> String {
    match code.to_ascii_uppercase().as_str() {
        "US" => t!("США"),
        "UK" | "GB" => t!("Великобритания"),
        "DE" => t!("Германия"),
        "NL" => t!("Нидерланды"),
        "CH" => t!("Швейцария"),
        "FR" => t!("Франция"),
        "SE" => t!("Швеция"),
        "FI" => t!("Финляндия"),
        "NO" => t!("Норвегия"),
        "DK" => t!("Дания"),
        "IS" => t!("Исландия"),
        "PL" => t!("Польша"),
        "CZ" => t!("Чехия"),
        "AT" => t!("Австрия"),
        "IT" => t!("Италия"),
        "ES" => t!("Испания"),
        "PT" => t!("Португалия"),
        "IE" => t!("Ирландия"),
        "BE" => t!("Бельгия"),
        "LU" => t!("Люксембург"),
        "EE" => t!("Эстония"),
        "LV" => t!("Латвия"),
        "LT" => t!("Литва"),
        "RO" => t!("Румыния"),
        "BG" => t!("Болгария"),
        "HU" => t!("Венгрия"),
        "SK" => t!("Словакия"),
        "SI" => t!("Словения"),
        "HR" => t!("Хорватия"),
        "RS" => t!("Сербия"),
        "GR" => t!("Греция"),
        "CY" => t!("Кипр"),
        "TR" => t!("Турция"),
        "UA" => t!("Украина"),
        "MD" => t!("Молдова"),
        "GE" => t!("Грузия"),
        "AM" => t!("Армения"),
        "AZ" => t!("Азербайджан"),
        "KZ" => t!("Казахстан"),
        "UZ" => t!("Узбекистан"),
        "KG" => t!("Кыргызстан"),
        "RU" => t!("Россия"),
        "BY" => t!("Беларусь"),
        "CA" => t!("Канада"),
        "MX" => t!("Мексика"),
        "BR" => t!("Бразилия"),
        "AR" => t!("Аргентина"),
        "CL" => t!("Чили"),
        "CO" => t!("Колумбия"),
        "PE" => t!("Перу"),
        "JP" => t!("Япония"),
        "KR" => t!("Южная Корея"),
        "SG" => t!("Сингапур"),
        "HK" => t!("Гонконг"),
        "TW" => t!("Тайвань"),
        "IN" => t!("Индия"),
        "TH" => t!("Таиланд"),
        "VN" => t!("Вьетнам"),
        "MY" => t!("Малайзия"),
        "ID" => t!("Индонезия"),
        "PH" => t!("Филиппины"),
        "AU" => t!("Австралия"),
        "NZ" => t!("Новая Зеландия"),
        "AE" => t!("ОАЭ"),
        "IL" => t!("Израиль"),
        "ZA" => t!("ЮАР"),
        "EG" => t!("Египет"),
        "NG" => t!("Нигерия"),
        other => english_country_name(other).unwrap_or(other).to_string(),
    }
}

fn english_country_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "AF" => "Afghanistan",
        "AL" => "Albania",
        "DZ" => "Algeria",
        "AD" => "Andorra",
        "AO" => "Angola",
        "BA" => "Bosnia and Herzegovina",
        "BH" => "Bahrain",
        "BD" => "Bangladesh",
        "BN" => "Brunei",
        "BO" => "Bolivia",
        "KH" => "Cambodia",
        "CM" => "Cameroon",
        "CR" => "Costa Rica",
        "DO" => "Dominican Republic",
        "EC" => "Ecuador",
        "ET" => "Ethiopia",
        "GH" => "Ghana",
        "GT" => "Guatemala",
        "IQ" => "Iraq",
        "JO" => "Jordan",
        "KE" => "Kenya",
        "KW" => "Kuwait",
        "LA" => "Laos",
        "LB" => "Lebanon",
        "LI" => "Liechtenstein",
        "MA" => "Morocco",
        "MC" => "Monaco",
        "ME" => "Montenegro",
        "MK" => "North Macedonia",
        "MM" => "Myanmar",
        "MN" => "Mongolia",
        "MT" => "Malta",
        "MU" => "Mauritius",
        "NP" => "Nepal",
        "OM" => "Oman",
        "PA" => "Panama",
        "PK" => "Pakistan",
        "PR" => "Puerto Rico",
        "QA" => "Qatar",
        "SA" => "Saudi Arabia",
        "SN" => "Senegal",
        "LK" => "Sri Lanka",
        "TJ" => "Tajikistan",
        "TM" => "Turkmenistan",
        "TN" => "Tunisia",
        "UY" => "Uruguay",
        "VE" => "Venezuela",
        _ => return None,
    })
}

pub fn parse_serverlist(text: &str, city_tr: &HashMap<(String, String), String>) -> ProtonCatalog {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return ProtonCatalog::default() };
    let Some(logicals) = v.get("LogicalServers").and_then(Value::as_array) else { return ProtonCatalog::default() };

    let mut by_country: BTreeMap<String, BTreeMap<String, Vec<ProtonServer>>> = BTreeMap::new();
    let mut by_server: HashMap<String, ProtonServer> = HashMap::new();

    for item in logicals {
        let online = item.get("Status").and_then(|s| s.as_bool().or_else(|| s.as_u64().map(|n| n > 0))).unwrap_or(false);
        if !online {
            continue;
        }
        let Some(name) = item.get("Name").and_then(Value::as_str) else { continue };
        let Some(exit) = item.get("ExitCountry").and_then(Value::as_str) else { continue };
        let entry = item.get("EntryCountry").and_then(Value::as_str).unwrap_or(exit);
        let city = item.get("City").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let load = item.get("Load").and_then(Value::as_u64).unwrap_or(0).min(100) as u8;
        let tier = item.get("Tier").and_then(Value::as_u64).unwrap_or(2) as u8;
        let feats = item.get("Features").and_then(Value::as_u64).unwrap_or(0);
        let exit_ip = item
            .get("Servers")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("ExitIP"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let srv = ProtonServer {
            name: name.to_string(),
            entry_country: entry.to_ascii_uppercase(),
            exit_country: exit.to_ascii_uppercase(),
            city: city.clone(),
            load,
            tier,
            p2p: feats & FEAT_P2P != 0,
            secure_core: feats & FEAT_SECURE_CORE != 0,
            tor: feats & FEAT_TOR != 0,
            ipv6: feats & FEAT_IPV6 != 0,
            exit_ip,
        };
        by_server.insert(srv.name.clone(), srv.clone());
        by_country
            .entry(srv.exit_country.clone())
            .or_default()
            .entry(city)
            .or_default()
            .push(srv);
    }

    let mut countries = Vec::with_capacity(by_country.len());
    for (code, city_map) in by_country {
        let mut cities = Vec::new();
        let mut total_servers = 0usize;
        let mut country_min_load = 100u8;
        let mut c_p2p = false;
        let mut c_sc = false;
        let mut c_tor = false;
        let mut c_free = false;

        for (city_en, mut srvs) in city_map {
            srvs.sort_by(|a, b| a.load.cmp(&b.load).then(a.name.cmp(&b.name)));
            let min_load = srvs.iter().map(|s| s.load).min().unwrap_or(0);
            let p2p = srvs.iter().any(|s| s.p2p);
            let sc = srvs.iter().any(|s| s.secure_core);
            let tor = srvs.iter().any(|s| s.tor);
            let free = srvs.iter().any(|s| s.tier == 0);

            total_servers += srvs.len();
            country_min_load = country_min_load.min(min_load);
            c_p2p |= p2p;
            c_sc |= sc;
            c_tor |= tor;
            c_free |= free;

            let disp = if city_en.is_empty() {
                t!("Другие серверы")
            } else {
                city_tr
                    .get(&(code.clone(), city_en.clone()))
                    .or_else(|| if code == "UK" { city_tr.get(&("GB".into(), city_en.clone())) } else { None })
                    .cloned()
                    .unwrap_or_else(|| city_en.clone())
            };
            cities.push(ProtonCity {
                name: city_en,
                display_name: disp,
                server_count: srvs.len(),
                min_load,
                p2p,
                secure_core: sc,
                tor,
                servers: srvs,
            });
        }
        cities.sort_by(|a, b| {
            a.name.is_empty().cmp(&b.name.is_empty()).then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
        });
        countries.push(ProtonCountry {
            name: country_name(&code),
            code,
            server_count: total_servers,
            min_load: if total_servers > 0 { country_min_load } else { 0 },
            p2p: c_p2p,
            secure_core: c_sc,
            tor: c_tor,
            free: c_free,
            cities,
        });
    }
    countries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    ProtonCatalog { countries, by_server }
}

pub fn cached_if_loaded() -> Option<Arc<ProtonCatalog>> {
    CACHE.lock().unwrap().as_ref().map(|(_, c)| c.clone())
}

pub fn load() -> Arc<ProtonCatalog> {
    let dir = cache_dir();
    let path = dir.join("serverlist.json");
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if let Some(mt) = mtime {
        if let Some((cached_mt, cat)) = CACHE.lock().unwrap().as_ref() {
            if *cached_mt == mt {
                return cat.clone();
            }
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            let tr = load_city_translations(&dir);
            let cat = Arc::new(parse_serverlist(&text, &tr));
            *CACHE.lock().unwrap() = Some((mt, cat.clone()));
            return cat;
        }
    }
    Arc::new(ProtonCatalog::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sample_serverlist() {
        let sample = r#"{
            "LogicalServers": [
                {
                    "Name": "US-MA#99",
                    "EntryCountry": "US",
                    "ExitCountry": "US",
                    "City": "Boston",
                    "Tier": 2,
                    "Features": 20,
                    "Load": 42,
                    "Status": true,
                    "Servers": [{"ExitIP": "79.127.160.216"}]
                }
            ]
        }"#;
        let mut tr = HashMap::new();
        tr.insert(("US".into(), "Boston".into()), "Бостон".into());
        let cat = parse_serverlist(sample, &tr);
        assert_eq!(cat.countries.len(), 1);
        assert_eq!(cat.countries[0].code, "US");
        assert!(cat.countries[0].p2p);
        assert_eq!(cat.countries[0].cities[0].display_name, "Бостон");
        assert_eq!(cat.by_server["US-MA#99"].exit_ip, "79.127.160.216");
    }
}
