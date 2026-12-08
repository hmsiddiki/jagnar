/** Asks the run screen's question bubble to open at a question (a waiting line clicked); taken once by the bubble. */
export const questions = $state<{ wanted: string | null }>({ wanted: null });

export function openQuestion(key: string): void {
  questions.wanted = key;
}
