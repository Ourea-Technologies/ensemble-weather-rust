//! Error handling: `PRO_REQUIRED` on a Pro-only option, recognising a free
//! key's `MONTHLY_QUOTA_EXCEEDED`, an out-of-coverage error by its code, and
//! the rate-limit state. Runs with or without `OUREA_API_KEY`.

use ensemble_weather::{Client, Error, ErrorCode, Point};

#[tokio::main]
async fn main() -> Result<(), Error> {
    // OUREA_API_KEY, if set: free API key, 1,000 coordinate forecasts a month.
    let client = Client::new()?;

    // Per-model breakdowns are Pro-only: no key or a free key gets 403
    // PRO_REQUIRED, a Pro key gets the forecast.
    match client.forecast("or/mt-hood-meadows").models(true).await {
        Ok(_) => println!("models: served (a Pro key)"),
        Err(e) if e.code() == Some(&ErrorCode::ProRequired) => {
            let api = e.api_error().expect("an API error");
            println!("models need Pro: {}", api.message());
        }
        Err(e) => return Err(e),
    }

    // A forecast by coordinates. A free key gets 1,000 a month; past that the
    // API answers 429 MONTHLY_QUOTA_EXCEEDED until 00:00 UTC on the 1st, and
    // `retry_after()` is the time until then. With no key it is PRO_REQUIRED,
    // which may name a nearby location that needs no key.
    match client.get_point_forecast(Point::new(45.33, -121.67)).await {
        Ok(_) => println!("coordinates: served"),
        Err(e) if e.code().map(ErrorCode::as_str) == Some("MONTHLY_QUOTA_EXCEEDED") => {
            println!(
                "monthly coordinate allowance used up; resets in {:?}",
                e.retry_after()
            );
        }
        Err(Error::Permission(e)) => match e.nearest_location() {
            Some(near) => println!(
                "coordinate forecasts need a key: try {} ({}, {:.1} km away)",
                near.url, near.slug, near.distance_km
            ),
            None => println!("coordinate forecasts need a key: {}", e.message()),
        },
        Err(Error::RateLimited(e)) => println!("rate limited; retry after {:?}", e.retry_after()),
        Err(e) => return Err(e),
    }

    // Northern Italy is outside the forecast domain (CONUS).
    match client.get_point_forecast(Point::new(45.0, 10.0)).await {
        Ok(f) => println!("unexpectedly got a forecast for {}", f.location.name),
        Err(e) if e.code() == Some(&ErrorCode::OutsideCoverage) => {
            let api = e.api_error().expect("an API error");
            println!(
                "outside coverage: {} (status {}, request {}; see {})",
                api.message(),
                api.status(),
                api.request_id().unwrap_or("-"),
                api.doc_url().unwrap_or("-")
            );
        }
        Err(Error::Permission(e)) => println!("no key: {}", e.message()),
        Err(Error::RateLimited(e)) => println!("rate limited; retry after {:?}", e.retry_after()),
        Err(e) => return Err(e),
    }

    let forecast = client.forecast("or/mt-hood-meadows").await?;
    match &forecast.meta.rate_limit {
        Some(rl) => {
            let n = |v: Option<u64>| v.map_or_else(|| "?".to_owned(), |v| v.to_string());
            println!(
                "rate limit: {} of {} left, resets in {} s (policy {})",
                n(rl.remaining),
                n(rl.limit),
                n(rl.reset),
                rl.policy.as_deref().unwrap_or("-")
            );
        }
        None => {
            println!("no rate-limit headers: this anonymous response is shared at the edge cache");
        }
    }
    Ok(())
}
