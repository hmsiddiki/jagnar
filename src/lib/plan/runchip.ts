/**
 * The model a step's run chip names: its last attempt's, else the step's own model, else the run's current one.
 * The run's current model is one slot for the whole run, so with two lanes it may belong to the other lane's step.
 */
export function runChipModel(
  lastAttempt: string | null | undefined,
  stepModel: string | null | undefined,
  runCurrent: string,
): string {
  return lastAttempt || stepModel || runCurrent;
}
