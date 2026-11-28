import { useState } from "react";
import type { MissionOptions } from "../../protocol/generated/MissionOptions";
import { TextInput } from "../../design/primitives/controls";
import { NumberInput, Switch } from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import { words } from "./model";
import styles from "./missions.module.css";

export const defaultMissionOptions: MissionOptions = {
  maxParallel: 2,
  approvePlan: true,
  approveMerges: true,
  maxReviewRounds: 1,
  validation: null,
};

export function quote(argument: string) {
  return /^[a-z0-9_.:/-]+$/i.test(argument)
    ? argument
    : "'" + argument.replaceAll("'", "'\\''") + "'";
}

export function useMissionOptions(
  initial: MissionOptions = defaultMissionOptions,
) {
  const [parallel, setParallel] = useState(initial.maxParallel);
  const [approvePlan, setApprovePlan] = useState(initial.approvePlan);
  const [approveMerges, setApproveMerges] = useState(initial.approveMerges);
  const [validation, setValidation] = useState(
    initial.validation?.argv.map(quote).join(" ") ?? "",
  );
  const [timeout, setTimeoutValue] = useState(
    initial.validation?.timeoutSecs ?? 600,
  );
  const [rounds, setRounds] = useState(initial.maxReviewRounds);
  const [numberErrors, setNumberErrors] = useState<
    Record<string, string | undefined>
  >({});
  let argv: string[] = [];
  let parseError: string | undefined;
  try {
    argv = words(validation);
  } catch (error) {
    parseError = HostError.from(error).message;
  }
  function numberError(key: string) {
    return (message?: string) =>
      setNumberErrors((old) => ({ ...old, [key]: message }));
  }
  return {
    options: {
      maxParallel: parallel,
      approvePlan,
      approveMerges,
      maxReviewRounds: rounds,
      validation: argv.length ? { argv, timeoutSecs: timeout } : null,
    },
    invalid: !!parseError || Object.values(numberErrors).some(Boolean),
    fields: (
      <section className={styles.formSection} aria-label="Mission options">
        <h2>Options</h2>
        <label>
          Max parallel
          <NumberInput
            label="Max parallel"
            value={parallel}
            min={1}
            max={4}
            onChange={setParallel}
            onError={numberError("parallel")}
          />
        </label>
        <div className={styles.option}>
          <span>Approve plan</span>
          <Switch
            label="Approve plan"
            checked={approvePlan}
            onChange={setApprovePlan}
          />
        </div>
        <div className={styles.option}>
          <span>Approve merges</span>
          <Switch
            label="Approve merges"
            checked={approveMerges}
            onChange={setApproveMerges}
          />
        </div>
        <label>
          Validation command
          <TextInput
            aria-label="Validation command"
            value={validation}
            onChange={(event) => setValidation(event.target.value)}
          />
        </label>
        {parseError && (
          <p className={styles.error} role="alert">
            {parseError}
          </p>
        )}
        {argv.length > 0 && (
          <div className={styles.args} aria-label="Validation arguments">
            {argv.map((item, i) => (
              <code key={i}>{JSON.stringify(item)}</code>
            ))}
          </div>
        )}
        <label>
          Timeout (seconds)
          <NumberInput
            label="Validation timeout"
            value={timeout}
            min={1}
            max={86400}
            onChange={setTimeoutValue}
            onError={numberError("timeout")}
          />
        </label>
        <label>
          Review rounds
          <NumberInput
            label="Review rounds"
            value={rounds}
            min={0}
            max={2}
            onChange={setRounds}
            onError={numberError("rounds")}
          />
        </label>
        {Object.values(numberErrors)
          .filter(Boolean)
          .map((message, index) => (
            <p key={index} role="alert" className={styles.error}>
              {message}
            </p>
          ))}
      </section>
    ),
  };
}
