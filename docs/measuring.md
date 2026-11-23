# Measuring impedance with the 1260

This guide is for measuring a component or a small network (a resistor, a
capacitor, an R ∥ C cell and so on) when you know what it is but not the
1260's command set. Every step uses `:` commands only: the program sends the
instrument commands for you.

The short version:

```
:zmeas c 1u cap1          # sweep a 1 µF capacitor into logs/cap1.csv
:zcal short               # optional: the same sweep with the leads shorted
uv run visualize/plot_impedance.py logs/cap1.csv --model c --short logs/short-....csv
```

The program logs the exact plot command when each sweep ends, so you can
copy it from the log.

## What you need

- The Solartron 1260 and a USB-GPIB adapter, set up as in the README
  ("Hardware setup").
- Four BNC leads, ending in clips or in BNC-to-breadboard adapters.
- The device under test (DUT).
- On the computer: this program, and `uv` for the plot scripts.

The 12601A component test module is not used. It wires the DUT to the
VOLTAGE 1 input, and V1 on this unit is faulty (it always reports input
overload). Everything here uses VOLTAGE 2 with plain BNC leads.

## Safety and limits

- The generator default is 1 V rms with no dc bias (`VB0`). Lower it with
  `amp=`, e.g. `amp=0.1`, for low-voltage or polarised parts.
- The generator delivers at most 60 mA. Keep `amp` below about 0.05 × the
  smallest |Z| you expect (in volts per ohm): at 1 V anything below 20 Ω
  overloads it. A 10 Ω part needs `amp=0.5` or less; a 1 Ω part `amp=0.05`.
  An overload is generator fault 22, see Troubleshooting.
- The generator Lo (the screen of its BNC) tolerates only 0.4 V from ground,
  and the voltage inputs 5 V common mode. Never measure a powered circuit.
- Discharge capacitors before connecting them.
- Polarised capacitors (electrolytic, tantalum): no bias is applied, so the
  part sees ±1.4 × `amp` peak. Use `amp=0.1` or less, well below the rated
  voltage.

## Wiring

Four BNC leads from the front panel. Only the centre conductors go to the DUT:

```
 1260 front panel                          DUT
 GENERATOR OUTPUT  centre ──────────┬────── HI side ──┐
 VOLTAGE 2  HI     centre ──────────┘                 │
                                                     [DUT]
 VOLTAGE 2  LO     centre ──────────┐                 │
 CURRENT           centre ──────────┴────── LO side ──┘

 all four screens: clipped together near the DUT, not to the DUT
```

How it works (manual §6.6.2.1 and Fig. 6.8): the generator drives a current
through the DUT into the CURRENT input, which is a virtual ground. VOLTAGE 2
measures the voltage across the DUT differentially, and the program shows
Z = V2 / I. The set-up the commands send selects V2 differential with
grounded screens.

- Clip V2 HI and V2 LO as close to the DUT body as you can, on the DUT side
  of the generator and current clips. Then the lead resistance carrying the
  current is outside the voltage measurement (4-terminal style).
- Keep the CURRENT and V2 LO leads short: capacitance on them hurts accuracy
  at high frequency (manual §6.5.1).
- Connect the screens of all four leads together near the DUT, so the leads
  pick up less noise.
- Above about 1 MHz the leads need 50 Ω matching (manual §6.3). The commands
  sweep 10 Hz to 100 kHz unless you ask for more with `range=`.

## Start the program

```sh
solartron --board 0 -a 12
```

To practise without the instrument, run `solartron --sim`. The simulator
always measures a Randles cell (100 Ω + 1 kΩ ∥ 1 µF), so try
`:zmeas randles 100 1k 1u` or `:zpoint rcp` there.

## Calibration (optional)

The leads add a little series resistance and inductance, and a little
capacitance across the DUT. Calibrate when that matters:

- low impedances (below about 10 Ω), where the lead resistance and
  inductance show above about 10 kHz;
- high impedances (above about 100 kΩ), where the lead capacitance shows.

The order is fixed: measure the DUT first, then the calibrations. `:zcal`
repeats the last `:zmeas` exactly (same set-up, same frequencies), so the
plot script can subtract the calibration point by point.

1. `:zmeas ...` with the DUT connected.
2. Remove the DUT. Clip the generator/V2 HI clips to the V2 LO/CURRENT clips,
   then run `:zcal short`. The program logs what to connect before it starts.
3. Separate the clips, keep them where they were with the DUT in place, and
   run `:zcal open`.

After each `:zcal` the program logs the plot command with `--short` and/or
`--open` added. You can do either calibration or both. A new `:zmeas`
starts over: calibrations always belong to the `:zmeas` before them.

## The commands

`:zmeas <kind> [values] [name] [options]` sends the set-up, records to
`logs/<name>.csv` (default `<kind>-<time>`), sweeps from high to low
frequency, waits for the end, then stops recording and turns the generator
off. It then logs the plot command. Esc aborts it and still turns the
generator off.

`:zpoint <kind> [values] [f=Hz] [options]` measures one point (1 kHz by
default, or the corner frequency of the values you give) and logs the
equivalent component values at that frequency. It is a quick check that the
wiring works and the part is roughly what you expect.

Values are optional. Either give all of a kind's values or none, with SI
suffixes (`1u`, `4.7k`, `10m`; `m` is milli, `M` is mega). They only choose
the frequency range: the plots show the fitted values, never the nominal
ones. A name cannot be a number, since numbers are read as values.

### r: resistor

Models R. Phase should be near 0° and |Z| flat.

```
:zpoint r
:zmeas r res1
uv run visualize/plot_impedance.py logs/res1.csv --model r
```

Values never narrow the range: a resistor is swept 100 kHz → 10 Hz. Below
about 10 Ω the lead inductance shows at the high end: use `:zcal short`.

### c: capacitor

Models C in series with its ESR. A good capacitor has phase near −90° and
|Z| falling with slope −1 (a factor 10 per decade). The ESR shows at the high
end, where |Z| flattens.

```
:zpoint c
:zmeas c 1u cap1
uv run visualize/plot_impedance.py logs/cap1.csv --model c
```

With a value, the sweep covers where 1 Ω ≤ |Z| ≤ 1 MΩ, inside 10 Hz..100 kHz.
For small capacitors (below about 1 nF) calibrate with `:zcal open`.

### l: inductor

Models L in series with its winding resistance R. Phase near +90° and |Z|
rising with slope +1 for a good inductor; at the low end R takes over and the
phase falls towards 0°.

```
:zpoint l
:zmeas l 10m ind1
uv run visualize/plot_impedance.py logs/ind1.csv --model l
```

With a value, the sweep covers where 1 Ω ≤ |Z| ≤ 1 MΩ.

### rcs: R and C in series

|Z| is flat (R) above the corner fc = 1/(2πRC) and falls with slope −1 below
it; the phase goes from 0° to −90° with −45° at fc.

```
:zpoint rcs 1k 1u
:zmeas rcs 1k 1u net1
uv run visualize/plot_impedance.py logs/net1.csv --model rcs
```

With values, the sweep covers fc/100 to fc·100, inside 10 Hz..100 kHz.

### rcp: R parallel C

|Z| is R below fc = 1/(2πRC) and falls with slope −1 above it; the Nyquist
plot is a semicircle of diameter R, with its top at fc.

```
:zpoint rcp 1k 1u
:zmeas rcp 1k 1u net2
uv run visualize/plot_impedance.py logs/net2.csv --model rcp
```

### rls: R and L in series

|Z| is R below fc = R/(2πL) and rises with slope +1 above it; the phase goes
from 0° to +90°.

```
:zpoint rls 100 10m
:zmeas rls 100 10m net3
uv run visualize/plot_impedance.py logs/net3.csv --model rls
```

### rlp: R parallel L

|Z| rises with slope +1 below fc = R/(2πL) and is R above it; the Nyquist
plot is a semicircle below the axis.

```
:zpoint rlp 100 10m
:zmeas rlp 100 10m net4
uv run visualize/plot_impedance.py logs/net4.csv --model rlp
```

### rlcs: R, L and C in series

A series resonance at f0 = 1/(2π√(LC)): |Z| has a minimum of R there and the
phase crosses 0°, capacitive below and inductive above. `:zpoint` does not
take this kind.

```
:zmeas rlcs 10 10m 1u net5
uv run visualize/plot_impedance.py logs/net5.csv --model rlcs
```

With values, the sweep covers f0/100 to f0·100. A sharp resonance (high Q)
needs more points near f0: add `points=60`.

### rlcp: R parallel L parallel C

A parallel resonance at f0 = 1/(2π√(LC)): |Z| has a maximum of R there,
inductive below and capacitive above. No `:zpoint`.

```
:zmeas rlcp 1k 10m 1u net6
uv run visualize/plot_impedance.py logs/net6.csv --model rlcp
```

### randles: Rs + (Rct ∥ Cdl)

The usual electrochemical cell model. |Z| goes from Rs + Rct at low
frequency to Rs at high frequency; the Nyquist plot is a semicircle from Rs
to Rs + Rct, with its top at fc = 1/(2π·Rct·Cdl). No `:zpoint`.

```
:zmeas randles 100 1k 1u cell1
uv run visualize/plot_impedance.py logs/cell1.csv --model randles
```

With values, the sweep covers fc/100 to fc·100.

### cpe: capacitor with frequency-dependent C and loss

A plot model only: record with `:zmeas c` and fit with `--model cpe`. It
models Rs in series with a constant phase element, Z = 1 / (Q (jω)^n), for
capacitors whose ESR and capacitance both drift with frequency (electrolytic,
tantalum). n = 1 is an ideal capacitor; below 1 the phase stays above −90° by
(1 − n) × 90° and the capacitance falls with frequency. The fit reports Rs, n
and `C@1kHz`, the capacitance with |Z_CPE| = 1/(ωC) at 1 kHz.

```
:zmeas c 10u cap2 amp=0.05
uv run visualize/plot_impedance.py logs/cap2.csv --model cpe
```

If the residual stays at a few percent, the loss is not a single power law
over the sweep: compare the measured phase at the low end with −n × 90°.

## Reading the results

`plot_impedance.py` prints the fitted values, writes them to
`<name>-fit.csv` next to the CSV, and saves four figures next to it, each as
an annotated and a clean PNG and HTML file (the HTML files are interactive):

- `<name>-bode-mag`: |Z| against frequency, log-log.
- `<name>-bode-phase`: phase against frequency.
- `<name>-rx`: Z′ and Z″ against frequency.
- `<name>-nyquist`: −Z″ against Z′, as on the program's Nyquist chart.

Each shows the measured points as the program's charts show them, the
fitted model as a line, and a note with the fitted values. With a
calibration, both the as-measured and the corrected points are drawn; the fit
uses the corrected ones. Points the 1260 flagged with an error (e.g. 81 input
overload) are drawn separately and left out of the fit.

The printout looks like this:

```
model: randles (Rs + (Rct ∥ Cdl)), 17 points fitted
Rs = 99.99881 Ω ± 0.00064 Ω (6.4e-04 %)
Rct = 1.0000075 kΩ ± 0.0000063 kΩ (6.3e-04 %)
Cdl = 0.9999982 µF ± 0.0000071 µF (7.1e-04 %)
fc = 159.1540 Hz ± 0.0015 Hz (9.5e-04 %)
fit residual = 2.0e-03 % rms (worst 3.4e-03 % at 3.995 kHz)
uncertainty is the statistical fit uncertainty (1σ), not the 1260's accuracy
```

(That is the simulator, `:zmeas randles 100 1k 1u`, which has almost no
noise. On hardware expect σ and residuals of tenths of a percent.)

- The ± is one standard deviation (1σ) of the fit: how well the data pins
  the value down, given the scatter of the points around the model. It is
  not the 1260's accuracy, which is a separate specification (manual
  chapter 1), and it does not include errors the model cannot see, such as
  uncalibrated leads.
- The residual is the rms difference between the data and the fitted model,
  relative to |Z|. A few tenths of a percent is normal. A residual of
  several percent means the model does not describe the part: try another
  kind, or look for a wiring problem at the worst point.
- Distrust a value whose part of the impedance is tiny compared to the
  rest. Near 0° phase the reactive part is small and noisy (e.g. the C of a
  big capacitor measured where its ESR dominates); near ±90° the resistive
  part is (e.g. the ESR of a good capacitor). Its σ is then large.
- Results outside 1 Ω..1 MΩ are less accurate: below 1 Ω the leads
  dominate (calibrate), above 1 MΩ the currents are tiny.

Several sweeps can be overlaid, for example two parts or before and after a
change:

```
uv run visualize/plot_sweep.py cmp a=logs/cap1.csv b=logs/cap2.csv --model c
```

The plot scripts render PNGs with a private copy of Chrome. If a script
stops with "Chrome for kaleido not found", install it once with
`cd visualize && uv run python -m graphstyle.setup` (about 360 MB, into
`visualize/chrome/`, which git ignores).

## Troubleshooting

- `reading error 81` (input overload) on many points: the voltage or current
  is too large for the auto range. Lower `amp=`. If it happens on every point
  with `v1`, use V2: V1 on this unit is faulty.
- Generator fault 22 (overload), 31 or 32: the program sends BREAK, stops
  the command and refuses to start the generator until you type `:ack`. The
  impedance was too low for the amplitude: lower `amp=` (see Safety and
  limits), check for a short circuit, then `:ack` and run the command again.
- Esc stops a running `:zmeas`, `:zcal` or `:zpoint` and turns the generator
  off. Esc Esc (BREAK) stops everything at once.
- Noisy points at the low-frequency end: raise the integration time,
  `int=5` or `int=10`. Each point then takes longer.
- Nothing recorded, or no `plot:` line: look in the log for the
  `recording to ...` line, which names the file actually written. An existing
  file is never overwritten; the program writes `name-2.csv` instead. If the
  sweep was aborted the log says "impedance sweep did not finish".
- `:zcal needs a finished :zmeas`: `:zcal` repeats the last `:zmeas` of this
  session, so run that first.
- The plot script says the calibration has different frequencies: the
  calibration was recorded after a different `:zmeas`. Run `:zcal` again
  right after the `:zmeas` it belongs to.
- `:zpoint` warns that X is not capacitive or not inductive: the part
  behaves unlike the kind at that frequency. Check the wiring, or measure at
  another frequency with `f=`.

## Command reference

| command | |
|---|---|
| `:zmeas <kind> [values] [name] [options]` | set-up, record to `logs/<name>.csv`, log sweep, wait, stop, generator off, log the plot command |
| `:zcal short\|open [name]` | the last `:zmeas` again with the leads shorted or open, recorded to `logs/<name>.csv` (default `short-<time>`, `open-<time>`) |
| `:zpoint <kind> [values] [f=Hz] [options]` | one point, generator off, log the equivalent values |
| `:help zmeas` | the kinds and their values |

Kinds: `r c l rcs rcp rls rlp rlcs rlcp randles` (`:zpoint`: the first
seven).

| option | default | |
|---|---|---|
| `amp=V` | 1 | generator amplitude, V rms |
| `int=s` | 1 | integration time per point |
| `v1` / `v2` | `v2` | voltage input (V1 is faulty on this unit) |
| `ac` / `dc` | `dc` | voltage input coupling |
| `range=f1:f2` | from the values, else 100 kHz:10 Hz | `:zmeas` only; f1 > f2 sweeps down; 10 µHz..32 MHz, warns above 1 MHz |
| `points=N` | 5 per decade, 20 for the default range | `:zmeas` only |
| `f=Hz` | corner of the values, else 1 kHz | `:zpoint` only |

A name with `/` or ending in `.csv` is used as a path instead of
`logs/<name>.csv`.

`:zpoint` logs, from R = Z′ and X = Z″ at ω = 2πf (Y = 1/Z = G + jB):

| kind | logged |
|---|---|
| `r` | R, X |
| `c`, `rcs` | Cs = −1/(ωX), ESR = R, D = R/\|X\| |
| `l`, `rls` | Ls = X/ω, Rs = R, Q = X/R |
| `rcp` | Rp = 1/G, Cp = B/ω |
| `rlp` | Rp = 1/G, Lp = −1/(ωB) |

Every command first sends the same set-up:
`IP2,1;OU2,0;DC2,0;RA2,0;RA3,0;SO2,3;CZ0;GT0;VB0;VA1;IS1;OP2,1;OS0`
(V2 differential, grounded screen, dc coupled, auto ranges, display
Z2 = V2/I as R, X, voltage drive, no bias, 1 V rms, 1 s, results over GPIB).
