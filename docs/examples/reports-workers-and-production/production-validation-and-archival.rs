use tenorquant::prelude::*;

fn fmt(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let snap_json = quotes.to_snapshot_json()?;
    let book = datasets::sample_book()?;
    let book_json = book.to_json()?;
    let usd = Currency::new("USD")?;

    let reloaded_mkt = datasets::calibrate_g10_market(
        &Quotes::from_snapshot_json(&snap_json)?,
    )?;
    let reloaded_book = Book::from_json(&book_json)?;

    let pv_orig = *book
        .valuation(&datasets::calibrate_g10_market(&quotes)?, usd)?
        .total
        .amount();
    let pv_reload = *reloaded_book
        .valuation(&reloaded_mkt, usd)?
        .total
        .amount();
    println!("Original Book PV : {} USD", fmt(pv_orig));
    println!(
        "Reloaded Book PV : {} USD (diff {:.2})",
        fmt(pv_reload),
        pv_reload - pv_orig
    );

    let bad_csv = "trade_id,kind,convention,tenor,notional,fixed_rate\n\
                   BAD1,mystery,X,5Y,-10,0.04\n";
    if let Err(Error::Validation(rep)) = Book::from_csv(bad_csv) {
        println!(
            "Caught ValidationError with >= 1 structured issue : {}",
            !rep.issues().is_empty()
        );
    }
    Ok(())
}
