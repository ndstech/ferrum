/** FER-610: catalog parity, live language switch and bilingual palette search. */
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import Keybar from '../components/Keybar.svelte';
import { actions, searchActions } from '../actions';
import { registerPane } from '../stores/panesRegistry.svelte';
import { ui } from '../uiState.svelte';
import { en, type Message } from './en';
import { id } from './id';
import { getLocale, normalizeLocale, setLocale, t } from './index.svelte';

afterEach(() => {
  cleanup();
  setLocale('en');
});

const forms = (m: Message) => (typeof m === 'string' ? [m] : [m.one, m.other]);
const placeholders = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

describe('catalog parity', () => {
  it('has the same keys in both languages', () => {
    expect(Object.keys(id).sort()).toEqual(Object.keys(en).sort());
  });

  it('has no empty string and uses the same placeholders', () => {
    const problems: string[] = [];
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      const source = forms(en[key]);
      const target = forms(id[key]);
      if ([...source, ...target].some((s) => s.trim() === '')) problems.push(`${key}: empty`);
      const names = (list: string[]) => [...new Set(list.flatMap(placeholders))].sort().join();
      if (names(source) !== names(target)) problems.push(`${key}: placeholders differ`);
    }
    expect(problems).toEqual([]);
  });
});

describe('English catalog', () => {
  /** Common Indonesian words that are not also English words. */
  const indonesian = new Set(
    (
      'ada adalah agar akan anda anggota antara arsip atau atur bagian bahasa baru batal belum ' +
      'berhasil berhenti berikut berjalan berkas berubah bisa boleh buat buka butuh cari catat ' +
      'coba dalam dan dapat dari daftar dengan di dibuka dilewati dipakai dipilih ditulis ekstrak ' +
      'gagal ganti gunakan hanya hapus harus hasil hilang ikut ini itu izin jadi jangan jendela ' +
      'jika juga kalau kami karena ke kecuali kembali kosong lagi lain lainnya langsung lanjutkan ' +
      'lebih lengkap lepas lewat lihat masih maupun melalui memakai membuka memuat menyalin ' +
      'menunggu mohon muat nama nonaktif oleh pada pakai paling pengaturan pengguna perlu pernah ' +
      'pilih pindah pindahkan pulihkan punya riwayat salah salin sama sampai saat saja sebagai ' +
      'sebelum sedang sehingga sekarang selalu selama selesai semua sendiri seperti sering ' +
      'sesuai setelah setiap siap simpan sudah supaya tambah tampilkan tanpa tanya telah tempel ' +
      'tentang tersedia tetap tidak tunggu tutup ubah ulang untuk urutkan yang ' +
      'favorit membatalkan mencari mirip persis perintah singkatan tipe'
    ).split(' '),
  );

  it('contains no Indonesian words', () => {
    const found = Object.entries(en).flatMap(([key, message]) =>
      forms(message as Message)
        .join(' ')
        .toLowerCase()
        .split(/[^a-z]+/)
        .filter((word) => indonesian.has(word))
        .map((word) => `${key}: ${word}`),
    );
    expect(found).toEqual([]);
  });
});

describe('language setting', () => {
  it('falls back to English for unknown values and sets the document language', () => {
    expect(normalizeLocale('id')).toBe('id');
    expect(normalizeLocale('xx')).toBe('en');
    expect(normalizeLocale(undefined)).toBe('en');
    setLocale('id');
    expect(document.documentElement.lang).toBe('id');
    setLocale('nope');
    expect(getLocale()).toBe('en');
    expect(document.documentElement.lang).toBe('en');
  });

  it('pluralizes English and inserts values as plain text', () => {
    expect(t('common.items', { count: 1 })).toBe('1 item');
    expect(t('common.items', { count: 2 })).toBe('2 items');
    expect(t('drives.tip.label', { value: '<b>$&</b>' })).toBe('Label: <b>$&</b>');
  });

  it('re-renders a mounted component without remounting it', async () => {
    const { getByRole } = render(Keybar);
    const button = getByRole('button', { name: 'F5 Copy' });
    setLocale('id');
    await tick();
    expect(getByRole('button', { name: 'F5 Salin' })).toBe(button);
  });

  it('action labels follow the language', () => {
    const copy = actions.find((a) => a.id === 'file.copy')!;
    const label = () => (typeof copy.label === 'function' ? copy.label() : copy.label);
    expect(label()).toBe('Copy to other pane');
    setLocale('id');
    expect(label()).toBe('Salin ke panel lain');
  });
});

describe('palette search', () => {
  let unregister = () => {};
  beforeEach(() => {
    // File actions are only offered when a pane with a selection is active.
    ui.activePane = 0;
    unregister = registerPane(0, {
      path: 'C:\\bench',
      selectedPaths: () => ['C:\\bench\\notes.txt'],
      cursorEntry: () => ({ name: 'notes.txt', path: 'C:\\bench\\notes.txt', isDir: false }),
      refresh: () => {},
      newTab: () => {},
      closeCurrentTab: () => {},
      goUp: () => {},
      openCursorEntry: () => {},
    });
  });
  afterEach(() => unregister());

  for (const locale of ['en', 'id'] as const) {
    it(`finds actions by English and Indonesian words (UI: ${locale})`, () => {
      setLocale(locale);
      const ids = (query: string) => searchActions(query, actions).map((a) => a.id);
      expect(ids('salin')).toContain('file.clipCopy');
      expect(ids('copy')).toContain('file.clipCopy');
      expect(ids('ganti nama')).toContain('file.rename');
      expect(ids('rename')).toContain('file.rename');
      expect(ids('folder baru')).toContain('file.mkdir');
      expect(ids('new folder')).toContain('file.mkdir');
    });
  }
});
