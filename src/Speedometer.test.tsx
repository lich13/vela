import { render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import Speedometer from "./Speedometer";

const marks = [
  { label: "1", level: 0.24 },
  { label: "5", level: 0.46 },
  { label: "20", level: 0.66 },
  { label: "100", level: 0.9 },
];

it("reads a rate as a meter from nothing to the top of the scale", () => {
  render(
    <Speedometer
      rate={{ costPerHour: "12.3456", level: 0.5, unpriced: false }}
      label="Codex 速率"
      name="Codex"
      color="var(--accent)"
    />,
  );
  const meter = screen.getByRole("meter", { name: "Codex 速率" });
  expect(meter).toHaveAttribute("aria-valuemin", "0");
  expect(meter).toHaveAttribute("aria-valuemax", "1");
  expect(meter).toHaveAttribute("aria-valuenow", "0.5");
  expect(meter).toHaveAttribute("aria-valuetext", "$12.3/h");
  expect(meter).toHaveClass("is-small", "is-live");
  expect(within(meter).getByText("Codex")).toBeInTheDocument();
  // The figures are rounded to fit; the whole of it is a hover away.
  expect(within(meter).getByTitle("$12.3456/h")).toHaveTextContent(/^\$12\.3$/);
});

it("turns the needle and lights the arc as far as the level", () => {
  const { container, rerender } = render(
    <Speedometer
      rate={{ costPerHour: "0", level: 0, unpriced: false }}
      label="Grok 速率"
      color="var(--accent-amber)"
    />,
  );
  const needle = container.querySelector<SVGElement>(".speedometer-needle")!;
  const lit = container.querySelector<SVGElement>(".speedometer-lit")!;
  // Nothing spent stands at the lower left, and nothing is lit.
  expect(needle.style.transform).toBe("rotate(150deg)");
  expect(lit.style.strokeDashoffset).toBe("200");
  expect(screen.getByRole("meter")).not.toHaveClass("is-live");

  rerender(
    <Speedometer
      rate={{ costPerHour: "5", level: 0.5, unpriced: false }}
      label="Grok 速率"
      color="var(--accent-amber)"
    />,
  );
  // Half way up is straight up.
  expect(needle.style.transform).toBe("rotate(270deg)");
  expect(lit.style.strokeDashoffset).toBe("150");
  expect(lit).toHaveAttribute("stroke", "var(--accent-amber)");

  rerender(
    <Speedometer
      rate={{ costPerHour: "200", level: 1, unpriced: false }}
      label="Grok 速率"
      color="var(--accent-amber)"
    />,
  );
  // The top of the scale is at the lower right, the long way round.
  expect(needle.style.transform).toBe("rotate(390deg)");
  expect(lit.style.strokeDashoffset).toBe("100");
});

it("draws the marks it is given but for the one its needle is at, and the track red past the last of them", () => {
  const dial = (level: number) => (
    <Speedometer
      size="large"
      rate={{ costPerHour: "8.5", level, unpriced: false }}
      label="总速率"
      name="总速率"
      marks={marks}
    />
  );
  const { container, rerender } = render(dial(0.55));
  const meter = screen.getByRole("meter", { name: "总速率" });
  expect(meter).toHaveClass("is-large");
  const drawn = () =>
    [...container.querySelectorAll(".speedometer-mark")].map(
      (mark) => mark.textContent,
    );
  expect(drawn()).toEqual(["1", "5", "20", "100"]);
  rerender(dial(0.65));
  expect(drawn()).toEqual(["1", "5", "100"]);
  expect(container.querySelector(".speedometer-zone")).toBeInTheDocument();
  // Without a colour of its own it is lit in the accent.
  expect(container.querySelector(".speedometer-lit")).toHaveAttribute(
    "stroke",
    "var(--accent)",
  );
});

it("draws no marks and no red on a dial given none", () => {
  const { container } = render(
    <Speedometer
      rate={{ costPerHour: "8.5", level: 0.53, unpriced: false }}
      label="Claude 速率"
      color="var(--accent-blue)"
    />,
  );
  expect(container.querySelector(".speedometer-mark")).toBeNull();
  expect(container.querySelector(".speedometer-zone")).toBeNull();
});

it("reads what could not be priced as 未定价, with no figure behind it", () => {
  render(
    <Speedometer
      rate={{ costPerHour: "0", level: 0, unpriced: true }}
      label="DSH 速率"
      color="var(--accent-emerald)"
    />,
  );
  const meter = screen.getByRole("meter", { name: "DSH 速率" });
  expect(meter).toHaveAttribute("aria-valuetext", "未定价");
  expect(within(meter).getByText("未定价")).not.toHaveAttribute("title");
});

it("formats post-rounding thresholds and sanitizes NaN/negative rates", () => {
  const cases: [string, string][] = [
    ["9.996", "$10.0/h"],
    ["99.96", "$100/h"],
    ["NaN", "$0.00/h"],
    ["-1", "$0.00/h"],
  ];
  const { rerender } = render(
    <Speedometer
      rate={{ costPerHour: "9.996", level: 0.5, unpriced: false }}
      label="边界速率"
      color="var(--accent)"
    />,
  );
  for (const [costPerHour, expected] of cases) {
    rerender(
      <Speedometer
        rate={{ costPerHour, level: 0.5, unpriced: false }}
        label="边界速率"
        color="var(--accent)"
      />,
    );
    const meter = screen.getByRole("meter", { name: "边界速率" });
    expect(meter).toHaveAttribute("aria-valuetext", expected);
    expect(meter).toHaveTextContent(expected);
  }
});
