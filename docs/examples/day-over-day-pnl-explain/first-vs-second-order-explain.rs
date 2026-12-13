use tenorquant::prelude::*;

fn fmt_signed(x: f64) -> String {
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
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let mkt0 = datasets::calibrate_desk_market(&datasets::desk_quotes()?)?;
    let mkt1 =
        datasets::calibrate_desk_market(&datasets::desk_next_quotes()?)?;
    let book = datasets::desk_book()?;
    let usd = Currency::new("USD")?;

    let ex1 = book.explain(&mkt0, &mkt1, usd, false)?;
    let ex2 = book.explain(&mkt0, &mkt1, usd, true)?;
    let unexp2 = ex2
        .second_order
        .as_ref()
        .map_or(ex2.first_order.unexplained, |s| s.unexplained);

    println!(
        "Total EOD P&L : {} | Carry & Roll : {} USD",
        fmt_signed(ex2.first_order.total_pnl),
        fmt_signed(ex2.first_order.carry)
    );
    println!(
        "1st-Order Unexplained Residual : {} USD",
        fmt_signed(ex1.first_order.unexplained)
    );
    println!("2nd-Order Unexplained Residual : {} USD", fmt_signed(unexp2));
    println!("{ex2}");
    ex2.show();
    Ok(())
}
