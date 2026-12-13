import tenorquant as tq

bad_csv = "instrument,value\n,not_a_number\nUNKNOWN:KEY,NaN\n"
try:
    tq.Quotes.from_csv("2026-11-20", bad_csv)
except tq.ValidationError as err:
    print(f"Caught {len(err.issues)} validation issues:")
    for issue in err.issues:
        print(f"  {issue['path']} -> {issue['message']}")
