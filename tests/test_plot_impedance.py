import math
import os

import numpy as np
import plot_impedance as pi
import pytest

F = np.logspace(5, 1, 20)

TRUTH: dict[str, list[float]] = {
    "r": [1e3],
    "c": [10.0, 1e-6],
    "l": [10.0, 10e-3],
    "rcs": [1e3, 1e-6],
    "rcp": [1e3, 1e-6],
    "rls": [100.0, 10e-3],
    "rlp": [100.0, 10e-3],
    "rlcs": [10.0, 10e-3, 1e-6],
    "rlcp": [1e3, 10e-3, 1e-6],
    "randles": [100.0, 1e3, 1e-6],
    "cpe": [1.0, 0.95, 10e-6],
}


def noisy(kind: str, seed: int = 1) -> pi.Complexes:
    z = pi.MODELS[kind].z(np.array(TRUTH[kind]), F)
    rng = np.random.default_rng(seed)
    return z * (1 + 0.005 * (rng.normal(size=F.size) + 1j * rng.normal(size=F.size)))


def test_every_kind_has_truth() -> None:
    assert set(TRUTH) == set(pi.MODELS)


@pytest.mark.parametrize("kind", TRUTH)
def test_fit_recovers_values(kind: str) -> None:
    r = pi.fit(kind, F, noisy(kind))
    assert isinstance(r, pi.Fit)
    for p, want in zip(r.params, TRUTH[kind]):
        assert p.value == pytest.approx(want, rel=0.02), p.name
        assert p.sigma is not None and math.isfinite(p.sigma), p.name
        assert p.sigma / p.value < 0.05, p.name
    assert r.residual_pct < 2


def test_cpe_with_n_one_is_a_capacitor() -> None:
    c = pi.MODELS["c"].z(np.array([1.0, 10e-6]), F)
    assert np.allclose(pi.MODELS["cpe"].z(np.array([1.0, 1.0, 10e-6]), F), c)


def test_cpe_guess_from_exact_data() -> None:
    z = pi.MODELS["cpe"].z(np.array(TRUTH["cpe"]), F)
    g = pi.MODELS["cpe"].guess(F, z)
    assert g[1] == pytest.approx(0.95, rel=0.01)
    assert g[2] == pytest.approx(10e-6, rel=0.01)


def test_corner_frequency_and_sigma() -> None:
    r = pi.fit("rcp", F, noisy("rcp"))
    assert isinstance(r, pi.Fit) and r.corner is not None
    assert r.corner.value == pytest.approx(1 / (2 * math.pi * 1e3 * 1e-6), rel=0.02)
    assert r.corner.sigma is not None and r.corner.sigma > 0


def test_exact_data_has_no_residual() -> None:
    z = pi.MODELS["randles"].z(np.array(TRUTH["randles"]), F)
    r = pi.fit("randles", F, z)
    assert isinstance(r, pi.Fit)
    assert r.residual_pct < 1e-6


def test_too_few_points_has_no_uncertainty() -> None:
    r = pi.fit("rcp", F[:1], noisy("rcp")[:1])
    assert isinstance(r, pi.Fit)
    assert all(p.sigma is None for p in r.params)
    assert "uncertainty unavailable" in pi.with_sigma(r.params[0])


def test_no_points() -> None:
    empty = np.array([], dtype=np.float64)
    assert pi.fit("r", empty, empty.astype(np.complex128)) == pi.TooFewPoints(0)


def sweep(z: pi.Complexes, f: pi.Floats = F) -> pi.Sweep:
    return pi.Sweep("x.csv", f, z, np.zeros(f.size, dtype=np.int64))


def test_short_correction_subtracts() -> None:
    zs = 0.1 + 2j * math.pi * F * 1e-6
    dut = np.full(F.size, 50 + 0j)
    out = pi.corrected(sweep(dut + zs), sweep(zs), None)
    assert np.allclose(out.z, dut)


def test_open_correction_removes_parallel_admittance() -> None:
    zo = 1 / (2j * math.pi * F * 10e-12)
    dut = np.full(F.size, 1e5 + 0j)
    measured = 1 / (1 / dut + 1 / zo)
    out = pi.corrected(sweep(measured), None, sweep(zo))
    assert np.allclose(out.z, dut)


def test_short_and_open_correction() -> None:
    zs = 0.2 + 2j * math.pi * F * 0.5e-6
    zo = 1 / (2j * math.pi * F * 20e-12)
    dut = pi.MODELS["rcp"].z(np.array([1e3, 1e-6]), F)
    # leads: series zs, then the open admittance across the DUT
    measured = zs + 1 / (1 / dut + 1 / (zo - zs))
    out = pi.corrected(sweep(measured), sweep(zs), sweep(zo))
    assert np.allclose(out.z, dut)


def test_calibration_errors_carry_over() -> None:
    cal = sweep(np.zeros(F.size, dtype=np.complex128))
    cal.err[3] = 81
    out = pi.corrected(sweep(np.ones(F.size, dtype=np.complex128)), cal, None)
    assert list(np.flatnonzero(out.err)) == [3]


def test_frequency_mismatch_names_first_point() -> None:
    other = F.copy()
    other[4] *= 1.01
    m = pi.same_points(sweep(np.ones(F.size) + 0j), sweep(np.ones(F.size) + 0j, other))
    assert isinstance(m, pi.Mismatch)
    assert "point 5" in m.why
    short = sweep(np.ones(5) + 0j, F[:5])
    assert isinstance(pi.same_points(sweep(np.ones(F.size) + 0j), short), pi.Mismatch)
    assert (
        pi.same_points(sweep(np.ones(F.size) + 0j), sweep(np.ones(F.size) + 0j)) is None
    )


def write(path: str, header: str, rows: list[str]) -> str:
    with open(path, "w") as f:
        f.write("\n".join([header, *rows]) + "\n")
    return path


HEADER = 'host_time,elapsed_s,freq [Hz],Z\' [Ω],"Z"" [Ω]",error,limits'


def test_load_reads_record_file(tmp_path: str) -> None:
    p = write(
        os.path.join(tmp_path, "a.csv"),
        HEADER,
        ["t,1,1e5,1.5e-1,1.7e0,0,0", "t,2,1e4,2e-1,-3e0,81,0"],
    )
    s = pi.load(p)
    assert isinstance(s, pi.Sweep)
    assert list(s.f) == [1e5, 1e4]
    assert s.z[1] == complex(0.2, -3.0)
    assert list(s.err) == [0, 81]


def test_load_rejects_other_coordinates(tmp_path: str) -> None:
    p = write(
        os.path.join(tmp_path, "b.csv"),
        "host_time,elapsed_s,freq [Hz],|Z| [Ω],θ [°],error,limits",
        ["t,1,1e5,1,2,0,0"],
    )
    b = pi.load(p)
    assert isinstance(b, pi.BadFile) and ":zmeas" in b.why


def test_corrected_csv_reads_back(tmp_path: str) -> None:
    p = os.path.join(tmp_path, "c.csv")
    pi.write_corrected(p, sweep(noisy("rcp")))
    s = pi.load(p)
    assert isinstance(s, pi.Sweep) and np.allclose(s.z, noisy("rcp"), rtol=1e-5)


@pytest.mark.parametrize(
    "p, text",
    [
        (pi.Param("C", "F", 1.0312e-6, 4.1e-9), "C = 1.0312 µF ± 0.0041 µF (0.40 %)"),
        (pi.Param("R", "Ω", 1000.4, 2.0), "R = 1.0004 kΩ ± 0.0020 kΩ (0.20 %)"),
        (pi.Param("L", "H", 0.01, None), "L = 10.000 mH (uncertainty unavailable)"),
        (pi.Param("n", "", 0.95012, 0.0031), "n = 0.95012 ± 0.00310 (0.33 %)"),
        (
            pi.Param("C", "F", 999.9982e-9, 7.1e-12),
            "C = 0.9999982 µF ± 0.0000071 µF (7.1e-04 %)",
        ),
    ],
)
def test_with_sigma(p: pi.Param, text: str) -> None:
    assert pi.with_sigma(p) == text


def test_parse_args_needs_model() -> None:
    assert isinstance(pi.parse_args(["a.csv"]), pi.UsageError)
    assert isinstance(pi.parse_args(["a.csv", "--model", "x"]), pi.UsageError)
    a = pi.parse_args(["a.csv", "--model", "c", "--short", "s.csv"])
    assert isinstance(a, pi.Args) and a.kind == "c" and a.short == "s.csv"
