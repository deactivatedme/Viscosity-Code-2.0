// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test } from "vitest";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import { emptySpec } from "./model";
import { PlanEditor } from "./PlanEditor";

afterEach(cleanup);

const step = (key: string): MissionPlanStep => ({
  key,
  title: `Title ${key}`,
  description: "",
  dependsOn: [],
  files: [],
  spec: emptySpec(),
});

function Harness() {
  const [draft, setDraft] = useState([step("t1"), step("t2")]);
  return (
    <PlanEditor id="test" draft={draft} setDraft={setDraft} adapters={[]} />
  );
}

test("a row's local state moves with its task, not with its position", async () => {
  const { container } = render(<Harness />);
  const details = () => [...container.querySelectorAll("details")];
  details()[0].open = true;
  fireEvent.change(screen.getByLabelText("Task 1 title"), {
    target: { value: "Edited t1" },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Move down task 1" }));
    await Promise.resolve();
  });
  expect(screen.getByLabelText("Task 2 title")).toHaveProperty(
    "value",
    "Edited t1",
  );
  expect(details().map((d) => d.open)).toEqual([false, true]);
});
