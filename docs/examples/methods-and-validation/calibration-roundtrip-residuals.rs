use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;
    let rep = market.report();
    println!("{rep}");
    rep.show();
    Ok(())
}
