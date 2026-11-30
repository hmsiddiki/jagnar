/** Whether the first-time setup wizard is open (shown on the Agents page). */
/** `auto`: O2-A, the wizard sets everything up by itself once it has looked at the machine (one yes first). */
export const wizard = $state({ open: false, auto: false });
