/**
 * The plan view's run panel (Run / Resume) belongs to the plan it was opened for. Kept as that plan's key rather than
 * a plain open flag: opening another project or plan file shows its panel closed, so the panel never opens by itself
 * there (its start form then imported that plan) and the first Run click there opens it instead of closing it.
 */
export function planKey(projectId: string, file: string): string {
  return `${projectId}\n${file}`;
}

/** Whether the run panel is open for the plan in view. */
export function panelOpen(openFor: string | null, projectId: string, file: string): boolean {
  return !!file && openFor === planKey(projectId, file);
}

/** What Run (or Resume) does: closes the panel of the plan in view, else opens it for that plan. */
export function panelToggled(openFor: string | null, projectId: string, file: string): string | null {
  return panelOpen(openFor, projectId, file) ? null : planKey(projectId, file);
}
