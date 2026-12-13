use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;
    let book = datasets::sample_book()?;

    let report = book.report(&market, None, Currency::new("USD")?)?;
    let text = report.to_text();
    let lines: Vec<&str> = text.lines().collect();
    let max_w = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let html = report.to_html();

    println!("Plain-text blotter lines : {}", lines.len());
    println!("Max plain-text width     : {max_w} cols");
    println!("HTML5 contains <svg>     : {}", html.contains("<svg"));
    println!(
        "HTML5 dark-theme ready   : {}",
        html.contains("prefers-color-scheme")
    );
    report.show();
    Ok(())
}
