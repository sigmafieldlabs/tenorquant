use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let bad_csv = "instrument,value\n,not_a_number\nUNKNOWN:KEY,NaN\n";
    if let Err(Error::Validation(report)) =
        Quotes::from_csv_shorthand(as_of, bad_csv)
    {
        println!("Caught {} validation issues:", report.issues().len());
        for issue in report.issues() {
            println!("  {} -> {}", issue.path, issue.message);
        }
    }
    Ok(())
}
