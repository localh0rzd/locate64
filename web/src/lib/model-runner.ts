import type { ModelEvent } from "./types";

/**
 * The shell both hosts share: one event goes to the model, the commands it
 * causes are executed, and the new view is published once, when the
 * outermost `send` is done (commands that answer at once send events too).
 */
export abstract class ModelRunner<Command> {
  private depth = 0;
  protected closed = false;

  constructor(protected model: { dispatch(eventJson: string): string }) {}

  /** What the host does for one command. */
  protected abstract execute(command: Command): void;
  /** The view after the outermost `send` (of `event`, when one was sent). */
  protected abstract publish(event?: ModelEvent): void;
  /** The model refused an event (stored state it cannot read, say): the page must not blank. */
  protected refused(): void {}

  /** Sends an event to the model, executes the commands it causes, and publishes the new view. */
  send(event: ModelEvent): void {
    if (this.closed) return;
    this.depth++;
    try {
      const commands = JSON.parse(this.model.dispatch(JSON.stringify(event))) as Command[];
      for (const command of commands) this.execute(command);
    } catch {
      this.refused();
    } finally {
      this.depth--;
    }
    this.publishIfDone(event);
  }

  /** Runs `work` (commands the model queued before the first event) as one step. */
  protected within(work: () => void): void {
    this.depth++;
    try {
      work();
    } finally {
      this.depth--;
    }
    this.publishIfDone();
  }

  private publishIfDone(event?: ModelEvent): void {
    if (this.depth === 0 && !this.closed) this.publish(event);
  }
}
