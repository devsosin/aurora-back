// Google Apps Script, run in the Gmail account that sends the mails of the app. Setup: DEPLOY.md.
// It removes the app's mails only: the privacy notice says they are gone after 30 days.
// A mail is one of them when all of these hold, so that nothing a person wrote is touched:
//   the sender name is SENDER_NAME, the subject is exactly one of SUBJECTS,
//   and it has the header "Auto-Submitted: auto-generated" that the app adds (src/services/mail.rs).

const SENDER_NAME = '오로라'; // MAIL_FROM_NAME of the server
const SUBJECTS = [ // src/services/letter.rs; a test there fails when one is missing
  '[오로라] 가입 확인 코드',
  '[오로라] 비밀번호 재설정 코드',
  '[오로라] 이미 가입한 이메일이에요',
  '[오로라] 가입이 완료됐어요',
  '[오로라] 광고성 정보 수신 동의 처리 결과',
  '[오로라] 광고성 정보 수신 동의 철회 처리 결과',
  '[오로라] 시험 메일',
];
// Gmail empties the trash only 30 days after a mail went there, which is too late. So a mail waits
// in the trash for a week, where it can be taken back, and is then removed for good. The script runs
// once a day, so both happen at most a day later than written here.
const TRASH_AFTER_DAYS = 21;
const DELETE_AFTER_DAYS = 28;

const DAY = 24 * 60 * 60 * 1000;

/** Lists what cleanUp would do, now and later. Changes nothing. */
function preview() {
  run(true);
}

/** Moves old mails of the app to the trash and removes older ones for good. */
function cleanUp() {
  run(false);
}

/** Runs cleanUp every day at about 4 in the morning. Running it again keeps one trigger. */
function install() {
  uninstall();
  ScriptApp.newTrigger('cleanUp').timeBased().everyDays(1).atHour(4).create();
}

function uninstall() {
  ScriptApp.getProjectTriggers()
    .filter((trigger) => trigger.getHandlerFunction() === 'cleanUp')
    .forEach((trigger) => ScriptApp.deleteTrigger(trigger));
}

function run(dryRun) {
  const started = Date.now();
  const count = { kept: 0, trashed: 0, deleted: 0, notOfApp: 0 };
  // The preview lists the new mails too, so that it shows something right after the setup.
  const query = 'from:me subject:오로라' + (dryRun ? '' : ' older_than:' + (TRASH_AFTER_DAYS - 1) + 'd');
  const ids = [];
  let pageToken;
  do {
    const page = Gmail.Users.Messages.list('me', { q: query, includeSpamTrash: true, maxResults: 500, pageToken });
    (page.messages || []).forEach((found) => ids.push(found.id));
    pageToken = page.nextPageToken;
  } while (pageToken);

  // The oldest first: what does not fit in this run is the youngest.
  ids.reverse();
  let done = 0;
  for (const id of ids) {
    // A run may take 6 minutes. The next day goes on.
    if (Date.now() - started > 5 * 60 * 1000) break;
    done += 1;
    const message = GmailApp.getMessageById(id);
    if (!isOfApp(message)) {
      count.notOfApp += 1;
      continue;
    }
    const age = (Date.now() - message.getDate().getTime()) / DAY;
    let action = 'kept';
    if (age >= DELETE_AFTER_DAYS) {
      action = 'deleted';
      if (!dryRun) Gmail.Users.Messages.remove('me', id);
    } else if (age >= TRASH_AFTER_DAYS && !message.isInTrash()) {
      action = 'trashed';
      if (!dryRun) message.moveToTrash();
    }
    count[action] += 1;
    // No address of a receiver in the log.
    if (dryRun) console.log(action + '\t' + Math.floor(age) + ' days\t' + message.getSubject());
  }
  console.log((dryRun ? 'preview, nothing changed: ' : '') + JSON.stringify(count) + ', not looked at: ' + (ids.length - done));
}

function isOfApp(message) {
  return (
    message.getFrom().replace(/"/g, '').startsWith(SENDER_NAME + ' <') &&
    SUBJECTS.includes(message.getSubject()) &&
    message.getHeader('Auto-Submitted') === 'auto-generated'
  );
}
