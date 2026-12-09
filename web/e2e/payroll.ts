// The summary's payments card against the API: what each employer owes, its history, and its own Excel file.
import { readFileSync } from 'node:fs';
import { expect, type Page } from '@playwright/test';
import { date, money } from './dashboard.ts';
import { say, type Key } from './messages.ts';

export async function checkPayroll(page: Page) {
	// «Ver» on the summary's card glides to the payments card and takes the focus along: it stayed on the page (pass
	// 29), then got there in one frame, 1039 px at once (pass 31).
	const review = page.getByRole('region', { name: say('review.title') });
	type Frames = { ys: number[] };
	await page.evaluate(() => {
		const w = window as unknown as Frames;
		w.ys = [];
		const step = () => {
			w.ys.push(scrollY);
			if (w.ys.length < 90) requestAnimationFrame(step);
		};
		requestAnimationFrame(step);
	});
	await review.getByRole('link', { name: say('review.see') }).click();
	await expect(page.locator('#payroll-title')).toBeFocused();
	await page.waitForFunction(() => (window as unknown as Frames).ys.length >= 90);
	const ys = await page.evaluate(() => (window as unknown as Frames).ys);
	const travel = Math.max(...ys) - Math.min(...ys);
	expect(travel).toBeGreaterThan(0);
	const steps = ys.slice(1).map((y, i) => Math.abs(y - ys[i]));
	expect(Math.max(...steps)).toBeLessThan(travel / 2);
	// It lands on the card, not on a title at the screen's foot with the card under it.
	const landed = await page.locator('#payroll').boundingBox();
	const room = page.viewportSize()?.height ?? 0;
	if (!landed) throw new Error('no payments card');
	const shown = Math.min(landed.y + landed.height, room) - Math.max(landed.y, 0);
	expect(shown).toBeGreaterThan(Math.min(landed.height, room) / 2);
	const today = await page.evaluate(() => {
		const now = new Date();
		const pad = (n: number) => String(n).padStart(2, '0');
		return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
	});
	const payroll = await (await page.request.get(`/api/v1/payroll?as_of=${today}`)).json();
	const section = page.getByRole('region', { name: say('payroll.title') });
	const [paid, nobody] = ['Example Co', 'Nobody Inc'].map((n) =>
		payroll.employers.find((e: { name: string }) => e.name === n)
	);

	// Worked by hand: the 6 May deposit settles April's second half; April's first and May's first are owed (due
	// on or before the account's last data, 31 May); from May's second half on there is no data yet.
	expect(paid.owed).toHaveLength(2);
	const card = section.getByRole('article', { name: 'Example Co' });
	await expect(card).toContainText(await money(page, paid.owed_total_minor));
	await expect(card).toContainText(say('payroll.owed_other', { count: 2 }));
	await expect(
		card.getByRole('list', { name: say('payroll.status.owed') }).getByRole('listitem')
	).toHaveCount(2);
	const noData = card.getByRole('paragraph').filter({ hasText: say('payroll.status.no_data') });
	await expect(noData).toBeVisible();
	await card.getByText(say('payroll.history'), { exact: true }).click();
	// Newest first, with three or more fortnights in a row without data as one row that counts them.
	const statuses: string[] = [];
	const runs: number[] = [];
	let run = 0;
	for (const { status } of [...paid.history.toReversed(), { status: 'end' }]) {
		if (status === 'no_data') {
			run += 1;
			continue;
		}
		if (run >= 3) runs.push(run);
		statuses.push(...Array(run >= 3 ? 1 : run).fill(say('payroll.status.no_data')));
		run = 0;
		if (status !== 'end') statuses.push(say(`payroll.status.${status}` as Key));
	}
	await expect(card.getByRole('table').locator('.chip')).toHaveText(statuses);
	expect(statuses).toContain(say('payroll.status.late'));
	expect(runs.length).toBeGreaterThan(0);
	for (const count of runs) {
		await expect(
			card.getByRole('rowheader', { name: say('payroll.fortnights_other', { count }) })
		).toBeVisible();
	}

	const start = await date(page, nobody.start, { day: 'numeric', month: 'short', year: 'numeric' });
	await expect(section.getByRole('article', { name: 'Nobody Inc' })).toContainText(
		say('payroll.no_deposits', { date: start })
	);

	// Its own file, at the card's day and in the page's language: the server's tests read the values; here, the name
	// and an Excel file's first bytes. Nobody Inc reads no deposit and offers none.
	const link = card.getByRole('link', { name: say('payroll.download') });
	const asked = new URL((await link.getAttribute('href')) ?? '', page.url()).searchParams;
	expect([asked.get('as_of'), asked.get('lang')]).toEqual([payroll.as_of, 'es']);
	const [file] = await Promise.all([page.waitForEvent('download'), link.click()]);
	expect(file.suggestedFilename()).toBe(`example-co-${payroll.as_of}.xlsx`);
	expect(
		readFileSync(await file.path())
			.subarray(0, 2)
			.toString()
	).toBe('PK');
	const quiet = section.getByRole('article', { name: 'Nobody Inc' });
	await expect(quiet.getByRole('link', { name: say('payroll.download') })).toHaveCount(0);
}
