/** FER-609: what the update notice and the Settings section show. */
import {
  checkForUpdate,
  installUpdate,
  listenUpdateAvailable,
  updateStatus,
  type UpdateOffer,
} from '../ipc/appUpdate';
import { prefs } from './prefsStore.svelte';
import { t } from '../i18n/index.svelte';
import { errorText } from '../i18n/errors';

export class UpdateStore {
  available = $state(false);
  currentVersion = $state('');
  offer = $state<UpdateOffer | null>(null);
  /** "Later" hides the notice for this run; Settings still shows the offer. */
  dismissed = $state(false);
  phase = $state<'idle' | 'checking' | 'installing'>('idle');
  /** Outcome of the last user action, empty when there is nothing to say. */
  message = $state('');

  /** Reads the backend state and follows the daily check. Returns the unlisten function. */
  async start(): Promise<() => void> {
    const status = await updateStatus();
    this.available = status.available;
    this.currentVersion = status.currentVersion;
    this.offer = status.offer;
    if (!status.available) return () => {};
    return listenUpdateAvailable((offer) => {
      if (offer.version !== this.offer?.version) this.dismissed = false;
      this.offer = offer;
    });
  }

  async check(): Promise<void> {
    if (!this.available || this.phase !== 'idle') return;
    this.phase = 'checking';
    this.message = '';
    try {
      this.offer = await checkForUpdate();
      this.dismissed = false;
      if (!this.offer) this.message = t('update.upToDate');
    } catch (e) {
      this.message = errorText(e);
    } finally {
      this.phase = 'idle';
    }
  }

  /** Only ever called from the Update button. */
  async install(): Promise<void> {
    if (!this.offer || this.phase !== 'idle') return;
    this.phase = 'installing';
    this.message = '';
    try {
      // The process ends without the normal close: save the session and settings first.
      await prefs.flush();
      await installUpdate();
    } catch (e) {
      this.message = errorText(e);
    } finally {
      this.phase = 'idle';
    }
  }
}

export const updates = new UpdateStore();
