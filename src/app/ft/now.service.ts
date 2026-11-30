import { Injectable, signal } from "@angular/core";

/** How often relative times ("Starts in 25 min") are brought up to date. */
const TICK_MS = 20_000;

/** The current time as a signal, in unix seconds, so that anything showing a relative time follows the clock. */
@Injectable({ providedIn: "root" })
export class NowService {
  private readonly current = signal(Math.floor(Date.now() / 1000));
  readonly now = this.current.asReadonly();

  constructor() {
    setInterval(() => this.current.set(Math.floor(Date.now() / 1000)), TICK_MS);
  }
}
