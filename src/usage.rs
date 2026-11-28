//! Uso do plano na Z.ai: os limites em vigor (janela de 5 horas e semanal) e o
//! consumo de tokens (hoje e nos últimos 7 dias).
//!
//! Usa os endereços de estatísticas da própria Z.ai, com a mesma chave da API.
//! Eles não constam na documentação oficial do plano, então qualquer mudança
//! lá aparece aqui como uma mensagem de erro, sem atrapalhar o resto.

use crate::model::now_secs;
use chrono::TimeZone;
use serde_json::Value;
use std::time::Duration;

/// O servidor de estatísticas conta as horas em UTC+7.
const SERVER_OFFSET_HOURS: i64 = 7;
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

#[derive(Debug, Clone, Default)]
pub struct QuotaLimit {
    pub label: String,
    pub used: u64,
    pub total: u64,
    pub remaining: u64,
    pub percent: u64,
    /// Quando o limite reinicia, em segundos desde a época Unix.
    pub resets_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Consumption {
    pub calls: u64,
    pub tokens: u64,
    pub by_model: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct UsageReport {
    pub plan: String,
    /// Limite da janela de 5 horas.
    pub window: Option<QuotaLimit>,
    pub weekly: Option<QuotaLimit>,
    pub today: Option<Consumption>,
    pub week: Option<Consumption>,
    /// Falha ao buscar só o consumo de tokens (os limites vieram).
    pub consumption_error: Option<String>,
    pub fetched_at: i64,
}

impl UsageReport {
    /// Maior percentual usado entre os limites, para o indicador compacto.
    pub fn highest_percent(&self) -> u64 {
        self.window
            .iter()
            .chain(self.weekly.iter())
            .map(|limit| limit.percent)
            .max()
            .unwrap_or(0)
    }
}

pub fn fetch(base_url: &str, api_key: &str) -> Result<UsageReport, String> {
    let origin = origin_of(base_url).ok_or_else(|| "Endereço da API inválido.".to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(25))
        .build();
    let get = |url: &str| -> Result<Value, String> {
        let response = agent
            .get(url)
            // O servidor de estatísticas espera a chave sem o "Bearer".
            .set("Authorization", api_key)
            .set("Accept-Language", "en-US,en")
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(code, response) => {
                    let body = response.into_string().unwrap_or_default();
                    format!("HTTP {code}: {}", crate::api::describe_error(&body))
                }
                other => format!("Não consegui conectar: {other}"),
            })?;
        response
            .into_json::<Value>()
            .map_err(|error| error.to_string())
    };

    let quota = get(&format!("{origin}/api/monitor/usage/quota/limit"))?;
    if quota["success"].as_bool() != Some(true) {
        return Err(quota["msg"]
            .as_str()
            .unwrap_or("Resposta inesperada do servidor de uso.")
            .to_string());
    }
    let mut report = UsageReport {
        plan: quota
            .pointer("/data/level")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        fetched_at: now_secs(),
        ..Default::default()
    };
    if let Some(limits) = quota.pointer("/data/limits").and_then(Value::as_array) {
        for (index, item) in limits.iter().enumerate() {
            let limit = parse_limit(item, index);
            if item["unit"].as_u64() == Some(6) {
                report.weekly = Some(limit);
            } else if report.window.is_none() {
                report.window = Some(limit);
            }
        }
    }

    let now_server = chrono::Utc::now() + chrono::Duration::hours(SERVER_OFFSET_HOURS);
    let start_of_today_local = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|start| chrono::Local.from_local_datetime(&start).earliest());
    let start_of_today_server = start_of_today_local
        .map(|start| {
            start.with_timezone(&chrono::Utc) + chrono::Duration::hours(SERVER_OFFSET_HOURS)
        })
        .unwrap_or(now_server - chrono::Duration::hours(24));
    let one_week_ago = now_server - chrono::Duration::days(7);

    match fetch_consumption(&get, &origin, start_of_today_server, now_server) {
        Ok(today) => report.today = Some(today),
        Err(error) => report.consumption_error = Some(error),
    }
    if report.consumption_error.is_none() {
        match fetch_consumption(&get, &origin, one_week_ago, now_server) {
            Ok(week) => report.week = Some(week),
            Err(error) => report.consumption_error = Some(error),
        }
    }
    Ok(report)
}

/// Consumo de tokens entre dois instantes (no relógio do servidor).
fn fetch_consumption(
    get: &dyn Fn(&str) -> Result<Value, String>,
    origin: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
) -> Result<Consumption, String> {
    let url = format!(
        "{origin}/api/monitor/usage/model-usage?startTime={}&endTime={}",
        encode(&start.format(TIME_FORMAT).to_string()),
        encode(&end.format(TIME_FORMAT).to_string())
    );
    let value = get(&url)?;
    if value["success"].as_bool() != Some(true) {
        return Err(value["msg"]
            .as_str()
            .unwrap_or("Resposta inesperada do servidor de uso.")
            .to_string());
    }
    Ok(parse_consumption(&value))
}

fn parse_consumption(value: &Value) -> Consumption {
    let mut consumption = Consumption {
        calls: value
            .pointer("/data/totalUsage/totalModelCallCount")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        tokens: value
            .pointer("/data/totalUsage/totalTokensUsage")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        by_model: Vec::new(),
    };
    if let Some(models) = value
        .pointer("/data/modelDataList")
        .and_then(Value::as_array)
    {
        for model in models {
            let name = model["modelName"].as_str().unwrap_or("").to_string();
            let tokens = model["totalTokens"].as_u64().unwrap_or(0);
            if !name.is_empty() && tokens > 0 {
                consumption.by_model.push((name, tokens));
            }
        }
    }
    consumption
}

fn parse_limit(item: &Value, index: usize) -> QuotaLimit {
    let number = item["number"].as_u64().unwrap_or(0);
    let label = match (item["unit"].as_u64(), number) {
        (Some(3), hours) => format!("{hours} horas"),
        (Some(6), _) => "Semanal".to_string(),
        _ => format!("Limite {}", index + 1),
    };
    let used = item["currentValue"].as_u64().unwrap_or(0);
    let total = item["usage"].as_u64().unwrap_or(0);
    let percent = item["percentage"].as_u64().unwrap_or(0);
    let percent = if percent > 0 {
        percent
    } else if total > 0 {
        used * 100 / total
    } else {
        0
    };
    QuotaLimit {
        label,
        used,
        total,
        remaining: item["remaining"]
            .as_u64()
            .unwrap_or(total.saturating_sub(used)),
        percent: percent.min(100),
        resets_at: item["nextResetTime"]
            .as_u64()
            .map(|ms| (ms / 1000) as i64)
            .unwrap_or(0),
    }
}

/// `https://api.z.ai/api/anthropic` vira `https://api.z.ai`.
fn origin_of(base_url: &str) -> Option<String> {
    let scheme_end = base_url.find("://")? + 3;
    let rest = &base_url[scheme_end..];
    let host_end = rest.find('/').unwrap_or(rest.len());
    Some(base_url[..scheme_end + host_end].to_string())
}

/// Espaços e outros caracteres precisam viajar codificados no endereço.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Número com separador de milhar: 7467 vira "7.467".
pub fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position) % 3 == 0 {
            out.push('.');
        }
        out.push(digit);
    }
    out
}

/// Quantidade de tokens em forma curta: 51650332 vira "51,7 mi".
pub fn tokens(value: u64) -> String {
    let compact = |divisor: f64, suffix: &str| {
        let number = value as f64 / divisor;
        if number >= 100.0 {
            format!("{number:.0} {suffix}")
        } else {
            format!("{number:.1} {suffix}").replace('.', ",")
        }
    };
    if value >= 1_000_000_000 {
        compact(1_000_000_000.0, "bi")
    } else if value >= 1_000_000 {
        compact(1_000_000.0, "mi")
    } else if value >= 1_000 {
        compact(1_000.0, "mil")
    } else {
        value.to_string()
    }
}

/// Hora de um instante: "18h04".
pub fn clock(secs: i64) -> String {
    chrono::Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|instant| instant.format("%Hh%M").to_string())
        .unwrap_or_default()
}

/// Quando o limite reinicia, em linguagem natural: "21h18" ou "sex., 28/11 às 13h48".
pub fn when(secs: i64) -> String {
    let Some(instant) = chrono::Local.timestamp_opt(secs, 0).single() else {
        return String::new();
    };
    if instant < chrono::Local::now() {
        return "em instantes".to_string();
    }
    let now = chrono::Local::now();
    if instant.date_naive() == now.date_naive() {
        instant.format("às %Hh%M").to_string()
    } else {
        use chrono::Datelike;
        let weekday = match instant.weekday() {
            chrono::Weekday::Mon => "seg.",
            chrono::Weekday::Tue => "ter.",
            chrono::Weekday::Wed => "qua.",
            chrono::Weekday::Thu => "qui.",
            chrono::Weekday::Fri => "sex.",
            chrono::Weekday::Sat => "sáb.",
            chrono::Weekday::Sun => "dom.",
        };
        format!(
            "{}, {:02}/{:02} {}",
            weekday,
            instant.day(),
            instant.month(),
            instant.format("às %Hh%M")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUOTA: &str = r#"{"code":200,"msg":"Operation successful","data":{"limits":[
        {"type":"CREDIT_LIMIT","unit":3,"number":5,"usage":28000,"currentValue":7467,"remaining":20532,"percentage":26,"nextResetTime":1795911518271},
        {"type":"CREDIT_LIMIT","unit":6,"number":1,"usage":140000,"currentValue":32545,"remaining":107454,"percentage":23,"nextResetTime":1796402900983}],
        "level":"max"},"success":true}"#;

    const USAGE: &str = r#"{"code":200,"data":{"totalUsage":{"totalModelCallCount":596,"totalTokensUsage":150363778},
        "modelDataList":[{"modelName":"GLM-5.3","tokensUsage":[10,20],"totalTokens":30},
                         {"modelName":"GLM-5.3-Flash","tokensUsage":[0,0],"totalTokens":0}],
        "granularity":"hourly"},"success":true}"#;

    #[test]
    fn reads_the_two_limits_of_the_plan() {
        let value: Value = serde_json::from_str(QUOTA).unwrap();
        let mut report = UsageReport::default();
        for (index, item) in value
            .pointer("/data/limits")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .enumerate()
        {
            let limit = parse_limit(item, index);
            if item["unit"].as_u64() == Some(6) {
                report.weekly = Some(limit);
            } else if report.window.is_none() {
                report.window = Some(limit);
            }
        }
        assert_eq!(report.highest_percent(), 26);
        let window = report.window.clone().unwrap();
        assert_eq!(window.label, "5 horas");
        assert_eq!(
            (window.used, window.total, window.remaining, window.percent),
            (7467, 28000, 20532, 26)
        );
        assert_eq!(window.resets_at, 1795911518);
        let weekly = report.weekly.clone().unwrap();
        assert_eq!(weekly.label, "Semanal");
        assert_eq!(weekly.percent, 23);
    }

    #[test]
    fn reads_token_consumption_by_model() {
        let value: Value = serde_json::from_str(USAGE).unwrap();
        let consumption = parse_consumption(&value);
        assert_eq!(consumption.calls, 596);
        assert_eq!(consumption.tokens, 150_363_778);
        assert_eq!(consumption.by_model, vec![("GLM-5.3".to_string(), 30)]);
    }

    #[test]
    fn extracts_the_origin_of_the_api_address() {
        assert_eq!(
            origin_of("https://api.z.ai/api/anthropic").as_deref(),
            Some("https://api.z.ai")
        );
        assert_eq!(
            origin_of("https://example.org:8443").as_deref(),
            Some("https://example.org:8443")
        );
        assert_eq!(origin_of("sem esquema"), None);
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(thousands(7467), "7.467");
        assert_eq!(thousands(140000), "140.000");
        assert_eq!(tokens(51650332), "51,7 mi");
        assert_eq!(tokens(950), "950");
        assert_eq!(encode("2026-11-28 21:00:00"), "2026-11-28%2021%3A00%3A00");
    }
}
