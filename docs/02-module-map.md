# Module map

TenorQuant retains 65 financial module identifiers in twelve packages and six layers. Identifiers organise specifications, tests, and reviews; they do not require separate Cargo crates.

| Package | Modules |
|---|---|
| `core` | CO01 Common · CO02 Time · CO03 Math & AD |
| `data` | DA01 Reference data · DA02 Market data |
| `market` | MK01 Market & curves · MK02 Calibration · MK03 FX rates · MK04 Volatility |
| `pricing` | PR01 Products · PR02 Payoffs · PR03 Models & engines |
| `analytics` | AN01 Risk · AN02 Portfolio & P&L · AN03 Market risk · AN04 XVA & margin · AN05 Synthetic markets · AN06 Strategies · AN07 Hedging & replication |
| `rates` | RT01 Conventions · RT02 Rate curves · RT03 Linear products · RT04 Bonds & futures · RT05 Inflation · RT06 Options · RT07 Models · RT08 Structured products · RT09 Strategy |
| `fx` | FX01 Conventions · FX02 Linear products · FX03 Options · FX04 Models · FX05 Structured products · FX06 Strategy |
| `credit` | CR01 Conventions · CR02 Survival curves · CR03 CDS, indices & risky bonds · CR04 Options · CR05 Models · CR06 Structured products · CR07 Strategy |
| `equity` | EQ01 Conventions · EQ02 Dividends & forwards · EQ03 Linear products · EQ04 Options · EQ05 Models · EQ06 Structured products · EQ07 Strategy |
| `commodity` | CM01 Conventions · CM02 Curves · CM03 Linear products · CM04 Options · CM05 Models · CM06 Structured products · CM07 Strategy |
| `hybrids` | HY01 Hybrid models · HY02 Quanto & composite products · HY03 Structured products |
| `api` | AP01 Shared binding support · AP02 Rates registration · AP03 FX registration · AP04 Credit registration · AP05 Equity registration · AP06 Commodity registration · AP07 Hybrids registration |

## Layers

| Layer | Meaning | Rule |
|---|---|---|
| L0 | Foundations | No dependency on another TenorQuant package |
| L1 | Reference and market data | Uses foundations only |
| L2 | Market objects | Uses foundations and data |
| L3 | Products and models | Uses layers below through explicit traits |
| L4 | Analytics | Sees asset classes through product and model interfaces |
| L5 | Bindings | Converts data and calls the Rust facade |

## Placement rules

1. Asset-neutral functionality belongs to the package for its layer.
2. Functionality specific to one asset class belongs to that asset-class package.
3. Functionality naming several asset classes belongs to hybrids.
4. Binding conversion and registration belong at the edge, never in computational crates.
5. Requirements flow upward through typed interfaces; lower layers never look up concrete products.
