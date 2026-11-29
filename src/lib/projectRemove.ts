import { ask } from "$lib/stores/confirm.svelte";
import { editor } from "$lib/stores/editor.svelte";
import { projects } from "$lib/stores/projects.svelte";
import { terminals } from "$lib/stores/terminals.svelte";
import { workspace } from "$lib/stores/workspace.svelte";

/** Removes a project from Qanuvi after asking (its files are never touched): the sidebar and the g2 notice. */
export async function removeProjectAsking(id: string, name: string): Promise<void> {
  const ok = await ask(`Remove ${name} from Qanuvi? Its files stay where they are.`, {
    title: "Remove project",
    okLabel: "Remove",
    cancelLabel: "Keep",
  });
  if (!ok) return;
  editor.forgetProject(id);
  terminals.forgetProject(id);
  workspace.forget(id);
  await projects.remove(id);
}
