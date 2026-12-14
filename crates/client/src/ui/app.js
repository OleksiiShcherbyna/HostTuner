'use strict';
// All text from servers goes into the page through text nodes, never as markup.
// The one-time address is spent; a reload must not present it again.
if (location.search) history.replaceState(null, '', '/');
// The token comes with the first page only; a reload of this tab reads it back.
let TOKEN = document.querySelector('meta[name=twc-token]').content;
try {
  if (TOKEN) sessionStorage.setItem('twc-token', TOKEN);
  else TOKEN = sessionStorage.getItem('twc-token') || '';
} catch (e) { /* without storage a reload needs a new start of twc */ }

const I18N = {
  ru: {
    subtitle: 'настройка серверов', servers: 'Серверы', add: '+ Добавить', all: 'Все', noServers: 'Пока нет серверов',
    addFirst: 'Добавьте сервер: адрес, пользователь и пароль или SSH-ключ. На самом сервере ничего устанавливать не нужно.',
    settings: 'Настройки', quit: 'Выйти', quitDone: 'Программа остановлена. Вкладку можно закрыть.', lost: 'Нет связи с программой twc. Запустите её снова.',
    name: 'Название', address: 'Адрес (IP или имя)', port: 'Порт', user: 'Пользователь', auth: 'Вход', byPassword: 'По паролю', byKey: 'По SSH-ключу', byAgent: 'ssh-agent / ключи по умолчанию',
    password: 'Пароль', keyPath: 'Путь к приватному ключу', passphrase: 'Пароль ключа (если есть)', sudoPassword: 'Пароль sudo (если отличается)', group: 'Группа (необязательно)',
    keepPassword: 'оставьте пустым, чтобы не менять', memoryOnly: 'Пароли хранятся только в памяти до выхода из программы и никуда не записываются.',
    save: 'Сохранить', cancel: 'Отмена', close: 'Закрыть', edit: 'Изменить', remove: 'Удалить', removeAsk: 'Удалить сервер из списка? На самом сервере ничего не изменится.',
    check: 'Проверить', connect: 'Подключиться', notChecked: 'Сервер ещё не проверен', checkHint: 'Проверка только читает: состояние системы, безопасность, обновления.',
    t_overview: 'Обзор', t_diagnose: 'Диагностика', t_updates: 'Обновления', t_programs: 'Программы', t_security: 'Безопасность', t_tune: 'Настройка', t_services: 'Службы', t_containers: 'Контейнеры', t_history: 'История', t_report: 'Отчёт',
    problems: 'Проблемы', warnings: 'Предупреждения', updates: 'Обновления', securityUpdates: 'обновлений безопасности', reboot: 'Нужна перезагрузка', yes: 'да', no: 'нет', toRestart: 'Служб ждут перезапуска',
    system: 'Система', kernel: 'Ядро', cpu: 'Процессор', memory: 'Память', disks: 'Диски', network: 'Сетевые интерфейсы', virt: 'Виртуализация', firewall: 'Файрвол', ports: 'Открытые порты', audit: 'Аудит безопасности', fix: 'Исправить',
    serverText: 'Сообщения самого сервера выводятся на английском.',
    run: 'Запустить', load: 'Загрузить', refresh: 'Обновить', seconds: 'Длительность замера, с', peer: 'Проверить задержку до host:port (необязательно)',
    cpuBusy: 'Загрузка CPU', iowait: 'Ожидание диска', steal: 'Отнято гипервизором', memFree: 'Свободная память', retrans: 'Повторы TCP', findings: 'Найдено', nothing: 'За время замера ничего не превысило порогов.',
    topCpu: 'Больше всех грузят CPU', topMem: 'Больше всех занимают память', topContainers: 'Контейнеры по CPU', throttled: 'тормозится лимитом', device: 'Устройство', waitMs: 'Ожидание, мс', busy: 'Занят, %',
    loadUpdates: 'Загрузить список', refreshIndexes: 'Обновить индексы (apt update)', installAll: 'Установить все', installSecurity: 'Только безопасность', installSelected: 'Выбранные', installExcept: 'Все, кроме выбранных',
    selectSecurity: 'Отметить безопасность', clear: 'Снять отметки', pkg: 'Пакет', from: 'Сейчас', to: 'Станет', security: 'безопасность', upToDate: 'Обновлений нет.',
    upgradePlan: 'Изменится пакетов: {n}', newDep: 'новая зависимость', noChange: 'apt ничего не изменит: возможно, эти обновления удерживаются.',
    upgradeWarn: 'Откатить обновление пакетов нельзя. Перед установкой сохраняются список пакетов и /etc. Пакеты могут перезапустить свои службы. Ничего не удаляется, сервер не перезагружается.',
    skippedWanted: 'Внимание: apt всё равно изменит отмеченные пропустить: {list}', refreshNote: 'Только загружает списки пакетов, ничего не устанавливает.',
    fixes: 'Исправления безопасности', effect: 'Что даёт', risk: 'Риск', preview: 'Что именно изменится', condMet: 'условия выполнены', condNot: 'сейчас нельзя', apply: 'Применить',
    loginPasswordWarn: 'Вы входите по паролю. После этого исправления вход по паролю перестанет работать, новое подключение не пройдёт, и изменение откатится само. Сначала переключите сервер на вход по ключу.',
    loginRootWarn: 'Вы входите как root. После этого исправления новое подключение не пройдёт, и изменение откатится само. Сначала войдите под другим администратором.',
    autoUndo: 'Если не подтвердить из нового подключения, изменение отменится само.',
    pending: 'Ждёт подтверждения: {what}', pendingHint: 'Программа откроет новое SSH-подключение. Если оно пройдёт, изменение останется; иначе отменится само.', confirmAccess: 'Подтвердить доступ', rollback: 'Откатить', confirmAll: 'Подтвердить все',
    profile: 'Назначение сервера', p_common: 'Не уверен (только диагностика)', p_web: 'Веб-сайт', p_database: 'База данных', p_blockchain: 'Блокчейн-нода', 'p_low-latency': 'Низкая задержка', p_files: 'Файловый сервер',
    s1: '1. Назначение и план', s2: '2. Замер «до»', s3: '3. Применить', s4: '4. Проверить доступ', s5: '5. Замер «после»', s6: '6. Итог',
    showPlan: 'Показать план', emptyPlan: 'Подходящих изменений нет: сервер уже настроен или для этого нет оснований.', setting: 'Параметр', change: 'Изменение', why: 'Зачем', needsReboot: 'требует перезагрузки', fullPlan: 'Полное объяснение плана',
    measureBefore: 'Измерить «до»', measureAfter: 'Измерить «после»', hasBaseline: 'Замер «до» уже есть.', noBaseline: 'Сначала нужен замер «до»: без него изменения не применяются.',
    measureWarn: 'Замер нагружает сервер: по пять коротких проходов каждого доступного теста. Не запускайте на нагруженном боевом сервере.', applyPlan: 'Применить план', applyWarn: 'Изменения записываются в журнал и откатываются одной кнопкой. Сервер не перезагружается.',
    applied: 'Применено. Номер изменения: {id}', expired: 'Изменение {id} не подтверждено вовремя: сервер возвращает прежние настройки. Проверьте историю.', compare: 'Сравнить', keep: 'Оставить', kept: 'Изменения оставлены. Откатить можно в разделе «История».', before: 'до', after: 'после', better: 'лучше', worse: 'хуже', nodiff: 'без разницы', unconfirmed: 'не подтверждено', notes: 'Замечания',
    services: 'Службы, ждущие перезапуска', restart: 'Перезапустить выбранные', noServices: 'Нет служб, ждущих перезапуска.', notRestartable: 'перезапустится при перезагрузке', restartWarn: 'Каждая служба будет на мгновение недоступна.', needrestartMissing: 'Не удалось проверить:',
    containers: 'Контейнеры', advice: 'Советы', noAdvice: 'Замечаний нет.', health: 'Проверка здоровья, с', limit: 'Лимит памяти', restarts: 'Перезапуски', none: 'нет',
    history: 'Что Tunewright менял на этом сервере', noHistory: 'Tunewright здесь ещё ничего не менял.', undo: 'Откатить', when: 'Когда', state: 'Состояние', what: 'Что',
    report: 'Полный отчёт', makeReport: 'Сформировать отчёт', download: 'Скачать HTML', latency: 'Обзор задержек', node: 'Проверка Ethereum-ноды', reportNote: 'Только чтение; занимает несколько секунд.',
    selected: 'Выбрано серверов: {n}', checkAll: 'Проверить', diagnoseAll: 'Диагностика', listUpdates: 'Список обновлений', securityAll: 'Установить обновления безопасности', upgradeAll: 'Установить все обновления', fixAll: 'Применить исправление…', results: 'Результаты', open: 'Открыть',
    confirmTitle: 'Подтверждение', typeWord: 'Введите {word}', onServers: 'Серверы', doIt: 'Выполнить', preparing: 'Узнаём, что изменится…',
    hostTitle: 'Новый сервер', hostText: 'Отпечаток ключа сервера {name}. Сравните его с тем, что показывает консоль сервера или панель хостинга.', trust: 'Отпечаток верный, доверять',
    hostChanged: 'Ключ сервера изменился. Это может быть переустановка или перехват соединения. Проверьте и удалите старую запись из known_hosts вручную.',
    queued: 'в очереди', running: 'выполняется', done: 'готово', failed: 'ошибка', started: 'Запущено',
    loadCatalogue: 'Загрузить каталог', installedOf: 'Установлено {n} из {m}', ticked: 'Отмечено: {n}', install: 'Установить', tickCategory: 'Отметить всю категорию', fromMaker: 'из {name}', haveOn: 'уже на {n} из {m}', offeredOn: 'есть только на {n} из {m}', installed: 'установлено',
    programsNote: 'Ничего не удаляется. Некоторые программы при установке запускают службу. Описания — от самого сервера, на английском.', nothingToInstall: 'Устанавливать нечего: всё отмеченное уже есть или не предлагается.',
    toInstall: 'Изменится пакетов: {n}', alreadyThere: 'Уже установлено: {list}', notOffered: 'На этом сервере не предлагается: {list}',
    connectsRepo: 'Сначала подключается официальный репозиторий {name} со своим ключом, только для своих пакетов:', snapNote: '{name}: официальный snap производителя, устанавливается с полным доступом к системе (classic).',
    restartHint: 'Службы, ждущие перезапуска, — на вкладке «Службы».', planChanged: 'План изменился после просмотра: ничего не установлено. Проверьте новый план.',
    'c_Files and editors': 'Файлы и редакторы', 'c_Clouds and infrastructure': 'Облака и инфраструктура', c_Monitoring: 'Мониторинг', c_Network: 'Сеть', c_Containers: 'Контейнеры', c_Development: 'Разработка', 'c_Security and maintenance': 'Безопасность и обслуживание', 'c_Web and data': 'Веб и данные', 'c_Your repositories': 'Ваши репозитории',
    step_connect: 'подключение', step_upload: 'отправка tw на сервер', step_run: 'выполняется на сервере', step_system: 'читаем систему', step_security: 'проверяем безопасность', step_updates: 'считаем обновления', step_services: 'службы и история', cancelJob: 'Отменить', sec: '{n} с', partialNote: 'Проверка ещё идёт: показано то, что уже готово.',
    'err_key-public': 'Укажите приватный ключ, без .pub.', 'err_key-missing': 'Файл ключа не найден. Укажите путь к приватному ключу, без .pub.', 'err_key-unreadable': 'Файл ключа не читается.', err_cancelled: 'Отменено до запуска.',
    stale: 'Список обновлений изменился после просмотра: ничего не установлено. Проверьте новый список.', binaries: 'Программа tw для серверов', binariesHint: 'Другую папку можно задать только при запуске: twc --bin-dir ПАПКА.', missing: 'не найдена',
  },
  en: {
    subtitle: 'server tuning', servers: 'Servers', add: '+ Add', all: 'All', noServers: 'No servers yet',
    addFirst: 'Add a server: address, user and a password or SSH key. Nothing has to be installed on the server.',
    settings: 'Settings', quit: 'Quit', quitDone: 'The program has stopped. You can close this tab.', lost: 'Lost the connection to twc. Start it again.',
    name: 'Name', address: 'Address (IP or host name)', port: 'Port', user: 'User', auth: 'Log in', byPassword: 'With a password', byKey: 'With an SSH key', byAgent: 'ssh-agent / default keys',
    password: 'Password', keyPath: 'Path to the private key', passphrase: 'Key passphrase (if any)', sudoPassword: 'sudo password (if different)', group: 'Group (optional)',
    keepPassword: 'leave empty to keep', memoryOnly: 'Passwords stay in memory until the program quits and are never written anywhere.',
    save: 'Save', cancel: 'Cancel', close: 'Close', edit: 'Edit', remove: 'Remove', removeAsk: 'Remove the server from this list? Nothing changes on the server.',
    check: 'Check', connect: 'Connect', notChecked: 'This server has not been checked yet', checkHint: 'The check only reads: system state, security, updates.',
    t_overview: 'Overview', t_diagnose: 'Diagnosis', t_updates: 'Updates', t_programs: 'Programs', t_security: 'Security', t_tune: 'Tuning', t_services: 'Services', t_containers: 'Containers', t_history: 'History', t_report: 'Report',
    problems: 'Problems', warnings: 'Warnings', updates: 'Updates', securityUpdates: 'security updates', reboot: 'Reboot needed', yes: 'yes', no: 'no', toRestart: 'Services to restart',
    system: 'System', kernel: 'Kernel', cpu: 'CPU', memory: 'Memory', disks: 'Disks', network: 'Network interfaces', virt: 'Virtualization', firewall: 'Firewall', ports: 'Listening ports', audit: 'Security audit', fix: 'Fix',
    serverText: 'Messages from the server itself are in English.',
    run: 'Run', load: 'Load', refresh: 'Refresh', seconds: 'Sampling window, s', peer: 'Time connections to host:port (optional)',
    cpuBusy: 'CPU busy', iowait: 'Disk wait', steal: 'Stolen by hypervisor', memFree: 'Memory available', retrans: 'TCP retransmits', findings: 'Findings', nothing: 'Nothing crossed a threshold in this window.',
    topCpu: 'Most CPU', topMem: 'Most memory', topContainers: 'Containers by CPU', throttled: 'throttled by limit', device: 'Device', waitMs: 'Wait, ms', busy: 'Busy, %',
    loadUpdates: 'Load the list', refreshIndexes: 'Refresh indexes (apt update)', installAll: 'Install all', installSecurity: 'Security only', installSelected: 'Selected', installExcept: 'All except selected',
    selectSecurity: 'Tick security', clear: 'Clear', pkg: 'Package', from: 'Installed', to: 'New', security: 'security', upToDate: 'No updates are waiting.',
    upgradePlan: 'Packages that will change: {n}', newDep: 'new dependency', noChange: 'apt would change nothing: these updates may be held back.',
    upgradeWarn: 'A package upgrade cannot be rolled back. The package list and /etc are saved first. Packages may restart their services. Nothing is removed and the server is not rebooted.',
    skippedWanted: 'Note: apt will still change packages you wanted to skip: {list}', refreshNote: 'Only downloads the package lists; installs nothing.',
    fixes: 'Security fixes', effect: 'Effect', risk: 'Risk', preview: 'What exactly changes', condMet: 'conditions met', condNot: 'not possible now', apply: 'Apply',
    loginPasswordWarn: 'You log in with a password. After this fix password login stops working, so the new connection will fail and the change will be undone. Switch this server to key login first.',
    loginRootWarn: 'You log in as root. After this fix the new connection will fail and the change will be undone. Log in as another administrator first.',
    autoUndo: 'Unless confirmed from a new connection, the change undoes itself.',
    pending: 'Waiting for confirmation: {what}', pendingHint: 'A new SSH connection is opened. If it works the change stays; otherwise it undoes itself.', confirmAccess: 'Confirm access', rollback: 'Roll back', confirmAll: 'Confirm all',
    profile: 'What is this server for', p_common: 'Not sure (diagnostics only)', p_web: 'Website', p_database: 'Database', p_blockchain: 'Blockchain node', 'p_low-latency': 'Low latency', p_files: 'File server',
    s1: '1. Purpose and plan', s2: '2. Measure before', s3: '3. Apply', s4: '4. Check access', s5: '5. Measure after', s6: '6. Outcome',
    showPlan: 'Show the plan', emptyPlan: 'There are no suitable changes: the server is already set up or nothing justifies a change.', setting: 'Setting', change: 'Change', why: 'Why', needsReboot: 'needs a reboot', fullPlan: 'Full explanation of the plan',
    measureBefore: 'Measure before', measureAfter: 'Measure after', hasBaseline: 'A baseline already exists.', noBaseline: 'A baseline is needed first: without it nothing is applied.',
    measureWarn: 'A measurement loads the server: five short rounds of every available test. Do not run it on a busy production server.', applyPlan: 'Apply the plan', applyWarn: 'Changes are journalled and can be rolled back with one button. The server is not rebooted.',
    applied: 'Applied. Change ID: {id}', expired: 'Change {id} was not confirmed in time: the server restores the previous settings. Check the history.', compare: 'Compare', keep: 'Keep', kept: 'The changes stay. You can roll them back under History.', before: 'before', after: 'after', better: 'better', worse: 'worse', nodiff: 'no difference', unconfirmed: 'unconfirmed', notes: 'Notes',
    services: 'Services waiting for a restart', restart: 'Restart selected', noServices: 'No service is waiting for a restart.', notRestartable: 'restarts at the next reboot', restartWarn: 'Each service is unavailable for a moment.', needrestartMissing: 'Could not check:',
    containers: 'Containers', advice: 'Advice', noAdvice: 'Nothing to point out.', health: 'Health check, s', limit: 'Memory limit', restarts: 'Restarts', none: 'none',
    history: 'What Tunewright changed on this server', noHistory: 'Tunewright has not changed anything here yet.', undo: 'Roll back', when: 'When', state: 'State', what: 'What',
    report: 'Full report', makeReport: 'Make the report', download: 'Download HTML', latency: 'Latency review', node: 'Ethereum node check', reportNote: 'Read-only; takes a few seconds.',
    selected: 'Servers selected: {n}', checkAll: 'Check', diagnoseAll: 'Diagnose', listUpdates: 'List updates', securityAll: 'Install security updates', upgradeAll: 'Install all updates', fixAll: 'Apply a fix…', results: 'Results', open: 'Open',
    confirmTitle: 'Confirm', typeWord: 'Type {word}', onServers: 'Servers', doIt: 'Proceed', preparing: 'Working out what will change…',
    hostTitle: 'New server', hostText: 'Key fingerprint of {name}. Compare it with what the server console or your hosting panel shows.', trust: 'The fingerprint is right, trust it',
    hostChanged: 'The server key has changed. It may be a reinstall or someone intercepting the connection. Check, then remove the old known_hosts entry yourself.',
    queued: 'queued', running: 'running', done: 'done', failed: 'failed', started: 'Started',
    loadCatalogue: 'Load the catalogue', installedOf: '{n} of {m} installed', ticked: 'Ticked: {n}', install: 'Install', tickCategory: 'Tick the whole category', fromMaker: 'from {name}', haveOn: 'already on {n} of {m}', offeredOn: 'offered on {n} of {m} only', installed: 'installed',
    programsNote: 'Nothing is removed. Some programs start a service when installed.', nothingToInstall: 'There is nothing to install: everything ticked is there already or is not offered.',
    toInstall: 'Packages that will change: {n}', alreadyThere: 'Already installed: {list}', notOffered: 'Not offered on this server: {list}',
    connectsRepo: 'First connects the official {name} repository with its signing key, used for its own packages only:', snapNote: '{name}: the maker\'s official snap, installed with full access to the system (classic).',
    restartHint: 'Services that need a restart are under Services.', planChanged: 'The plan changed after the preview: nothing was installed. Review the new plan.',
    step_connect: 'connecting', step_upload: 'sending tw to the server', step_run: 'running on the server', step_system: 'reading the system', step_security: 'checking security', step_updates: 'counting updates', step_services: 'services and history', cancelJob: 'Cancel', sec: '{n} s', partialNote: 'The check is still running: this is what is ready.',
    'err_key-public': 'Give the private key, without .pub.', 'err_key-missing': 'The key file was not found. Give the path of the private key, without .pub.', 'err_key-unreadable': 'The key file cannot be read.', err_cancelled: 'Cancelled before it started.',
    stale: 'The list of updates changed after the preview: nothing was installed. Review the new list.', binaries: 'The tw program for servers', binariesHint: 'Another folder can be chosen only at start: twc --bin-dir DIR.', missing: 'not found',
  },
};

let lang = 'ru';
try { lang = localStorage.getItem('twc-lang') === 'en' ? 'en' : 'ru'; } catch (e) { /* storage may be unavailable */ }
function t(key, values) {
  let text = I18N[lang][key] ?? I18N.en[key] ?? key;
  for (const [name, value] of Object.entries(values || {})) text = text.replace('{' + name + '}', value);
  return text;
}

/** Errors that start with a known code are shown in the page's language. */
function errorText(message) {
  const code = String(message).split(':')[0];
  return I18N[lang]['err_' + code] || message;
}

// ---------------------------------------------------------------- DOM

function h(tag, attrs, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else if (key === 'class') node.className = value;
    else if (key === 'checked' || key === 'value' || key === 'disabled' || key === 'open') node[key] = value;
    else node.setAttribute(key, value === true ? '' : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}
function bar(fraction, color) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('viewBox', '0 0 100 14');
  const width = Math.max(0.6, Math.min(100, (fraction || 0) * 100));
  const rect = document.createElementNS(ns, 'path');
  // Square at the baseline, rounded at the data end.
  const r = Math.min(1.2, width);
  rect.setAttribute('d', `M0 1H${width - r}Q${width} 1 ${width} 5V9Q${width} 13 ${width - r} 13H0Z`);
  rect.style.fill = color;
  svg.append(rect);
  return svg;
}
function barList(rows, color) {
  const max = Math.max(...rows.map((r) => r.value), 1e-9);
  return h('div', { class: 'bars' }, rows.map((r) => [
    h('span', { class: 'small' }, r.label),
    h('span', { title: r.title || r.label + ': ' + r.text }, bar(r.value / max, color || 'var(--accent)')),
    h('span', { class: 'value' }, r.text),
  ]));
}
const badge = (text, kind) => h('span', { class: 'badge ' + (kind || '') }, text);
const card = (title, ...children) => h('section', { class: 'card stack' }, title ? h('h3', null, title) : null, children);
const spinner = () => h('span', { class: 'spinner', role: 'status' });
function toast(text, kind) {
  const node = h('div', { class: 'toast ' + (kind || '') }, text);
  document.getElementById('toasts').append(node);
  setTimeout(() => node.remove(), 7000);
}

// ---------------------------------------------------------------- state

const ui = {
  data: null, seen: '', selected: null, checked: new Set(), tab: 'overview', group: null,
  overview: {},   // server id -> {at, value}
  jobs: {},       // server id -> action -> job
  fetched: new Set(), waiting: new Map(), starting: new Set(), forms: {}, bulk: null, bulkPrograms: new Set(), catalogue: false, stopped: false, hostAsked: new Set(),
};
const servers = () => ui.data?.servers || [];
const serverById = (id) => servers().find((s) => s.id === id);
function form(id) {
  return (ui.forms[id] ||= { seconds: 5, peer: '', chosen: new Set(), services: new Set(), programs: new Set(), profile: 'common', applied: null, measuredAfter: false, finished: false });
}

async function api(path, body) {
  const response = await fetch(path, {
    method: 'POST', headers: { 'X-TWC-Token': TOKEN, 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}),
  });
  const value = await response.json();
  if (!response.ok) throw new Error(errorText(value.error || response.status));
  return value;
}

/** Starts an action; resolves with the finished jobs. */
async function start(action, ids, params, consent) {
  // The buttons are disabled from the click on, not only once the server has answered.
  const marks = ids.map((id) => id + ':' + action);
  marks.forEach((m) => ui.starting.add(m));
  render();
  let jobs;
  try {
    ({ jobs } = await api('/api/start', { action, servers: ids, params: params || {}, consent: consent || [] }));
  } catch (error) {
    toast(error.message, 'error');
    return [];
  } finally {
    marks.forEach((m) => ui.starting.delete(m));
  }
  const finished = jobs.map((id, i) => {
    const byAction = (ui.jobs[ids[i]] ||= {});
    // A very quick job may already have been fetched by the timer.
    if (ui.fetched.has(id)) {
      const job = byAction[action];
      // finishedJob has already announced a changed host key.
      if (job?.state === 'failed' && job.kind !== 'hostkey-changed') toast(serverById(ids[i])?.name + ': ' + job.error, 'error');
      return Promise.resolve(job);
    }
    if (byAction[action]?.id !== id) byAction[action] = { id, server: ids[i], action, state: 'queued' };
    return new Promise((resolve) => ui.waiting.set(id, [...(ui.waiting.get(id) || []), resolve]));
  });
  poll();
  return Promise.all(finished);
}

let polling = false;
async function poll() {
  if (polling || ui.stopped) return;
  polling = true;
  try {
    const data = await api('/api/state');
    ui.data = data;
    for (const summary of data.jobs) {
      const byAction = (ui.jobs[summary.server] ||= {});
      const current = byAction[summary.action];
      if (current && current.id > summary.id) continue;
      if (summary.state === 'done' || summary.state === 'failed') {
        if (!ui.fetched.has(summary.id)) {
          const job = await api('/api/job', { id: summary.id });
          job.error = errorText(job.error);
          ui.fetched.add(summary.id);
          byAction[summary.action] = job;
          finishedJob(job);
        }
      } else byAction[summary.action] = summary;
    }
    for (const server of data.servers) {
      if (server.checked && ui.overview[server.id]?.at !== server.checked) {
        const { overview } = await api('/api/overview', { id: server.id });
        ui.overview[server.id] = { at: server.checked, value: overview };
      }
    }
    if (ui.selected === null && data.servers.length) ui.selected = data.servers[0].id;
    render();
  } catch (error) {
    if (!ui.stopped) toast(t('lost'), 'error');
  } finally {
    polling = false;
  }
}

function finishedJob(job) {
  const resolvers = ui.waiting.get(job.id);
  const server = serverById(job.server);
  const name = server ? server.name : '';
  if (job.state === 'failed' && job.kind !== 'cancelled') {
    if (job.kind === 'hostkey' && job.fingerprints.length) askHostKey(job);
    else if (job.kind === 'hostkey-changed') toast(name + ': ' + t('hostChanged'), 'error');
    else if (resolvers) toast(name + ': ' + job.error, 'error');
  }
  if (resolvers) { ui.waiting.delete(job.id); resolvers.forEach((resolve) => resolve(job)); }
}

// ---------------------------------------------------------------- dialogs

function modal(title, body, buttons, onClose) {
  const overlay = h('div', { class: 'overlay' });
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    onClose?.();
    overlay.classList.add('closing');
    // Nothing in a closing dialog can be pressed a second time.
    overlay.inert = true;
    setTimeout(() => overlay.remove(), 140);
  };
  overlay.append(h('div', { class: 'modal stack', role: 'dialog', 'aria-modal': 'true' },
    h('h2', null, title), body,
    h('div', { class: 'row' }, h('span', { class: 'spacer' }), buttons(close))));
  overlay.addEventListener('keydown', (e) => { if (e.key === 'Escape') close(); });
  document.getElementById('layer').append(overlay);
  overlay.querySelector('input, select, button')?.focus();
  return close;
}

/** Asks the person to type each word. Nothing runs until all match exactly. */
function consent({ words, lines, ids, run, danger }) {
  const inputs = words.map((word) => h('input', { autocomplete: 'off', spellcheck: 'false', 'data-word': word }));
  const button = h('button', { class: 'primary', disabled: true }, t('doIt'));
  const update = () => { button.disabled = inputs.some((i) => i.value.trim() !== i.dataset.word); };
  inputs.forEach((i) => i.addEventListener('input', update));
  const body = h('div', { class: 'stack' },
    h('div', { class: 'row' }, h('span', { class: 'muted' }, t('onServers') + ':'), ids.map((id) => badge(serverById(id)?.name, danger ? 'serious' : ''))),
    lines,
    words.map((word, i) => h('label', { class: 'field' },
      h('span', null, t('typeWord', { word: '' }), h('span', { class: 'word' }, word)), inputs[i])));
  const close = modal(t('confirmTitle'), body, (done) => [
    h('button', { onclick: done }, t('cancel')), button,
  ]);
  let sent = false;
  const go = () => { if (sent || button.disabled) return; sent = true; close(); run(words); };
  button.addEventListener('click', go);
  inputs.forEach((i) => i.addEventListener('keydown', (e) => { if (e.key === 'Enter') go(); }));
}

function askHostKey(job) {
  const key = job.server + ':' + job.fingerprints.join();
  if (ui.hostAsked.has(key)) return;
  ui.hostAsked.add(key);
  const server = serverById(job.server);
  const body = h('div', { class: 'stack' }, h('p', null, t('hostText', { name: server?.name })), h('pre', null, job.fingerprints.join('\n')));
  modal(t('hostTitle'), body, (close) => [
    h('button', { onclick: close }, t('cancel')),
    h('button', { class: 'primary', onclick: async () => {
      close();
      try {
        await api('/api/trust', { id: job.server, fingerprints: job.fingerprints });
        start('overview', [job.server]);
      } catch (error) { toast(error.message, 'error'); }
    } }, t('trust')),
  ], () => ui.hostAsked.delete(key));
}

function serverDialog(server) {
  const value = server || { auth: 'password', user: 'root', port: '' };
  const fields = {
    name: h('input', { value: value.name || '' }),
    host: h('input', { value: value.host || '', placeholder: '203.0.113.10' }),
    port: h('input', { value: value.port || '', placeholder: '22', inputmode: 'numeric' }),
    user: h('input', { value: value.user || 'root' }),
    auth: h('select', null, [['password', t('byPassword')], ['key', t('byKey')], ['agent', t('byAgent')]].map(([v, label]) => h('option', { value: v }, label))),
    password: h('input', { type: 'password', autocomplete: 'new-password', placeholder: server?.has_password ? t('keepPassword') : '' }),
    key_path: h('input', { value: value.key_path || '', list: 'keys', placeholder: '~/.ssh/id_ed25519' }),
    passphrase: h('input', { type: 'password', autocomplete: 'new-password' }),
    sudo_password: h('input', { type: 'password', autocomplete: 'new-password' }),
    group: h('input', { value: value.group || '' }),
  };
  fields.auth.value = value.auth;
  const field = (key, label) => h('label', { class: 'field', 'data-field': key }, h('span', null, label), fields[key]);
  const body = h('div', { class: 'stack' },
    field('name', t('name')),
    h('div', { class: 'two' }, field('host', t('address')), field('port', t('port'))),
    field('user', t('user')), field('auth', t('auth')),
    field('password', t('password')), field('key_path', t('keyPath')), field('passphrase', t('passphrase')),
    field('sudo_password', t('sudoPassword')), field('group', t('group')),
    h('datalist', { id: 'keys' }, (ui.data?.keys || []).map((k) => h('option', { value: k }))),
    h('p', { class: 'muted small' }, t('memoryOnly')));
  const toggle = () => {
    const show = (key, on) => { body.querySelector(`[data-field=${key}]`).hidden = !on; };
    show('password', fields.auth.value === 'password');
    show('key_path', fields.auth.value === 'key');
    show('passphrase', fields.auth.value === 'key');
    show('sudo_password', fields.user.value.trim() !== 'root');
  };
  fields.auth.addEventListener('change', toggle);
  fields.user.addEventListener('input', toggle);
  const close = modal(server ? t('edit') : t('add').replace('+ ', ''), body, (done) => [
    h('button', { onclick: done }, t('cancel')),
    h('button', { class: 'primary', onclick: save }, t('save')),
  ]);
  toggle();
  let saving = false;
  async function save() {
    if (saving) return;
    saving = true;
    const request = Object.fromEntries(Object.entries(fields).map(([k, input]) => [k, input.value]));
    if (server) request.id = server.id;
    try {
      const { id } = await api('/api/server', request);
      close();
      if (server && (server.host !== request.host.trim() || String(server.port || '') !== request.port.trim() || server.user !== request.user.trim())) {
        delete ui.jobs[id];
        delete ui.forms[id];
      }
      ui.selected = id;
      ui.tab = 'overview';
      delete ui.overview[id];
      await poll();
      start('overview', [id]);
    } catch (error) { saving = false; toast(error.message, 'error'); }
  }
  body.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target.tagName === 'INPUT') save(); });
}

function settingsDialog() {
  const body = h('div', { class: 'stack' }, h('h3', null, t('binaries')),
    (ui.data?.binaries || []).map((b) => h('div', { class: 'row' }, badge(b.arch, b.path ? 'good' : 'warn'), h('span', { class: 'mono small' }, b.path || b.error || t('missing')))),
    h('p', { class: 'muted small' }, t('binariesHint')));
  modal(t('settings'), body, (close) => [h('button', { onclick: close }, t('close'))]);
}

// ---------------------------------------------------------------- actions

const jobOf = (id, action) => ui.jobs[id]?.[action];
const resultOf = (id, action) => { const j = jobOf(id, action); return j?.state === 'done' ? j.result : null; };
const isBusy = (id, action) => ui.starting.has(id + ':' + action) || ['queued', 'running'].includes(jobOf(id, action)?.state);
const anyBusy = (id) => Object.keys(ui.jobs[id] || {}).some((a) => isBusy(id, a));

function actionButton(id, action, label, params, extra) {
  return h('button', { class: extra?.class ?? 'primary', disabled: isBusy(id, action), onclick: () => start(action, [id], typeof params === 'function' ? params() : params) },
    isBusy(id, action) ? spinner() : null, ' ', label);
}

function failure(id, action) {
  const job = jobOf(id, action);
  if (job?.state !== 'failed') return null;
  return h('div', { class: 'banner error' }, h('div', { class: 'grow' }, job.kind === 'hostkey-changed' ? t('hostChanged') + '\n' + job.error : job.error),
    job.kind === 'hostkey' && job.fingerprints?.length ? h('button', { onclick: () => askHostKey(job) }, t('trust')) : null);
}

/** How far apt says it is. */
function meter(job) {
  if (!job.progress) return null;
  const percent = Math.round(job.progress.share * 100);
  return h('div', null,
    h('div', { class: 'meter', role: 'progressbar', 'aria-valuenow': percent, 'aria-valuemin': 0, 'aria-valuemax': 100 }, h('i', { style: 'width:' + percent + '%' })),
    h('div', { class: 'muted small' }, percent + '% · ' + job.progress.text));
}

/** What a waiting or running job is doing, for how long, and a way out while it waits. */
function jobStatus(job) {
  const running = job.state === 'running';
  return h('div', { class: 'stack tight' },
    h('div', { class: 'row muted', role: 'status' }, spinner(),
      h('span', null, running && job.step ? t('step_' + job.step) : t(job.state)),
      h('span', { class: 'elapsed small', 'data-since': (running ? job.began : job.started) || '' }),
      job.state === 'queued' && job.id ? h('button', { class: 'small', onclick: async () => {
        try { await api('/api/cancel', { id: job.id }); } catch (error) { toast(error.message, 'error'); }
        poll();
      } }, t('cancelJob')) : null),
    meter(job) || (running ? h('div', { class: 'meter waiting' }, h('i')) : null));
}

function progress(id, action) {
  const job = jobOf(id, action);
  if (!['queued', 'running'].includes(job?.state)) return null;
  return h('div', { class: 'stack' }, jobStatus(job), job.tail ? h('div', { class: 'log' }, job.tail) : null);
}

/** Preview first, then ask for the word, then upgrade. `choose` gives the parameters per server. */
async function upgrade(ids, choose) {
  const plans = ids.map((id) => ({ id, params: choose(id) })).filter((p) => p.params);
  if (!plans.length) return;
  toast(t('preparing'));
  const previews = await Promise.all(plans.map((p) => start('preview-upgrade', [p.id], p.params)));
  const ready = plans.map((p, i) => ({ ...p, job: previews[i][0] })).filter((p) => p.job?.state === 'done' && p.job.result.length);
  if (!ready.length) {
    // A failed preview has already said why.
    if (previews.every((jobs) => jobs[0]?.state === 'done')) toast(t('noChange'));
    return;
  }
  const lines = h('div', { class: 'stack' }, ready.map((p) => {
    const skipped = p.job.result.filter((x) => (p.skip || p.params.skip || []).includes(x.name)).map((x) => x.name);
    return h('div', { class: 'stack' },
      h('h3', null, serverById(p.id)?.name + ' — ' + t('upgradePlan', { n: p.job.result.length })),
      skipped.length ? h('div', { class: 'banner' }, t('skippedWanted', { list: skipped.join(', ') })) : null,
      h('pre', null, p.job.result.map((x) => `${x.name}  ${x.old || '(' + t('newDep') + ')'} → ${x.new}`).join('\n')));
  }), h('div', { class: 'banner' }, t('upgradeWarn')));
  consent({ words: ['UPGRADE'], lines, ids: ready.map((p) => p.id), danger: true, run: async (words) => {
    // The server installs only if apt still proposes exactly the list shown above.
    const done = await Promise.all(ready.map((p) => start('upgrade', [p.id], { ...p.params, plan: p.job.result }, words)));
    const stale = ready.filter((p, i) => done[i][0]?.kind === 'stale-plan').map((p) => p.id);
    for (const p of ready) {
      if (!stale.includes(p.id)) form(p.id).chosen.clear();
      start('updates', [p.id]); start('overview', [p.id]);
    }
    // Show the new list and ask again.
    if (stale.length) { toast(t('stale')); upgrade(stale, choose); }
  } });
}

function applyFix(ids, fix) {
  const warnings = [];
  for (const id of ids) {
    const s = serverById(id);
    if (fix === 'ssh-password-off' && s.auth === 'password') warnings.push(s.name + ': ' + t('loginPasswordWarn'));
    if (fix === 'ssh-root-login-off' && s.user === 'root') warnings.push(s.name + ': ' + t('loginRootWarn'));
  }
  const words = fix === 'ssh-password-off' ? ['APPLY', 'KEY LOGIN OK'] : ['APPLY'];
  const previews = ids.map((id) => (resultOf(id, 'fixes') || []).find((f) => f.id === fix)).map((f, i) => f && h('pre', null, serverById(ids[i]).name + '\n' + f.preview));
  const lines = h('div', { class: 'stack' }, h('h3', null, fix), previews,
    warnings.map((w) => h('div', { class: 'banner error' }, w)),
    fix === 'auto-updates-on' ? null : h('div', { class: 'banner' }, t('autoUndo')));
  consent({ words, lines, ids, danger: true, run: async (typed) => {
    await start('fix-apply', ids, { fix }, typed);
    for (const id of ids) { if (resultOf(id, 'fixes')) start('fixes', [id]); }
  } });
}

/** The last line `tw` printed: what happened, without the question before it. */
const outcome = (job) => job.result.text.trim().split('\n').pop();

function confirmPending(list) {
  consent({ words: ['ACCESS OK'], lines: h('p', null, t('pendingHint')), ids: [...new Set(list.map((p) => p.server))], run: async (words) => {
    for (const p of list) {
      const action = p.kind === 'fix' ? 'fix-confirm' : 'net-confirm';
      const [job] = await start(action, [p.server], { id: p.id }, words);
      if (job?.state !== 'done') continue;
      if (p.kind === 'net') form(p.server).needsConfirm = false;
      toast(serverById(p.server)?.name + ': ' + outcome(job), 'good');
    }
  } });
}

function rollback(id, kind, change) {
  consent({ words: ['ROLLBACK'], lines: h('p', { class: 'mono small' }, change), ids: [id], danger: true, run: async (words) => {
    const [job] = await start(kind === 'fix' ? 'fix-rollback' : 'rollback', [id], { id: change }, words);
    if (job?.state === 'done') {
      toast(outcome(job), 'good');
      const f = form(id);
      if (f.applied === change) { f.needsConfirm = false; f.applied = null; f.measuredAfter = false; f.finished = true; }
      if (resultOf(id, 'history')) start('history', [id]);
    }
  } });
}

function pendingBanners() {
  const list = ui.data?.pending || [];
  if (!list.length) return null;
  return h('div', { class: 'stack' }, list.map((p) => {
    return h('div', { class: 'banner' },
      h('span', { class: 'countdown', 'data-deadline': p.deadline }),
      h('div', { class: 'grow' }, h('strong', null, serverById(p.server)?.name + ' — ' + t('pending', { what: p.what })), h('div', { class: 'muted small' }, t('pendingHint'))),
      h('button', { class: 'primary', disabled: isBusy(p.server, p.kind === 'fix' ? 'fix-confirm' : 'net-confirm'), onclick: () => confirmPending([p]) }, t('confirmAccess')),
      h('button', { class: 'danger', onclick: () => rollback(p.server, p.kind, p.id) }, t('rollback')));
  }), list.length > 1 ? h('div', { class: 'row' }, h('button', { onclick: () => confirmPending(list) }, t('confirmAll'))) : null);
}

// ---------------------------------------------------------------- views

const SEVERITY = { problem: '!', warn: '▲', info: 'i', ok: '✓' };
const finding = (level, title, detail, action) => h('div', { class: 'finding' },
  h('span', { class: 'mark ' + level, 'aria-label': level }, SEVERITY[level] || 'i'),
  h('div', { class: 'grow' }, title, detail ? h('div', { class: 'muted small' }, detail) : null), action);
const tile = (value, label, fraction, color) => h('div', { class: 'tile' },
  h('div', { class: 'value' }, value), h('div', { class: 'label' }, label),
  fraction === undefined ? null : h('div', { class: 'meter' }, meterFill(fraction, color)));
function meterFill(fraction, color) {
  const fill = h('i');
  fill.style.width = Math.max(0, Math.min(100, fraction * 100)) + '%';
  if (color) fill.style.background = color;
  return fill;
}
const gib = (kib) => (kib ? (kib / 1048576).toFixed(1) + ' GiB' : '?');
/** `sda (214748364800 bytes)` as `sda 200 GiB`, without loop, RAM and optical devices. */
const realDisks = (list) => list.filter((d) => !/^(loop|ram|zram|sr)\d/.test(d))
  .map((d) => d.replace(/\((\d+) bytes\)/, (_, n) => (n / 1073741824).toFixed(0) + ' GiB')).join(', ');
const stamp = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString(lang === 'ru' ? 'ru-RU' : 'en-GB') : '—');

function overviewTab(s) {
  const job = jobOf(s.id, 'overview');
  // Until there is a full result, show the parts that have arrived.
  const early = isBusy(s.id, 'overview') && job?.partial?.scan ? { audit: [], history: [], ...job.partial, partial: true } : null;
  const o = ui.overview[s.id]?.value || early;
  const head = h('div', { class: 'row' }, actionButton(s.id, 'overview', t('check')), h('span', { class: 'muted small' }, o ? stamp(s.checked) : t('checkHint')));
  if (!o) return [head, failure(s.id, 'overview'), progress(s.id, 'overview') || h('div', { class: 'card empty' }, t('notChecked'))];
  const scan = o.scan || {};
  const count = (level) => o.audit.filter((a) => a.severity === level).length;
  const updates = o.updates || [];
  const security = o.security_count ?? updates.filter((u) => u.security).length;
  const waiting = o.updates ? updates.length : o.update_count;
  const unknown = o.partial ? '…' : '?';
  const order = { problem: 0, warn: 1, info: 2, ok: 3 };
  const rows = [
    ['system', scan.os], ['kernel', `${scan.kernel || '?'} (${scan.architecture})`], ['cpu', `${scan.cpu_count || '?'} × ${scan.cpu_model || '?'}`],
    ['memory', gib(scan.memory_total_kib)], ['virt', scan.virtualization || t('no')], ['disks', realDisks(scan.disks || [])],
    ['network', (scan.interfaces || []).join(', ')], ['firewall', scan.firewall || '?'], ['ports', (scan.listening_ports || []).join(', ')],
  ];
  const audited = o.audit.length > 0 || !o.partial;
  return [head, failure(s.id, 'overview'), progress(s.id, 'overview'), o.partial ? h('p', { class: 'muted small' }, t('partialNote')) : null,
    h('div', { class: 'grid' },
      tile(audited ? count('problem') : unknown, t('problems')), tile(audited ? count('warn') : unknown, t('warnings')),
      tile(waiting ?? unknown, t('updates') + ' · ' + (waiting === undefined || waiting === null ? unknown : security) + ' ' + t('securityUpdates')),
      tile(o.reboot_required === undefined ? unknown : o.reboot_required ? t('yes') : t('no'), t('reboot')),
      tile(o.services ? o.services.length : unknown, t('toRestart'))),
    h('div', { class: 'grid wide' },
      card(t('audit'), h('div', null, [...o.audit].sort((a, b) => order[a.severity] - order[b.severity]).map((a) =>
        finding(a.severity, a.text, a.area, a.fix ? h('button', { class: 'small', onclick: () => { ui.tab = 'security'; start('fixes', [s.id]); render(); } }, t('fix')) : null))),
        h('p', { class: 'muted small' }, t('serverText'))),
      card(t('system'), h('table', null, rows.map(([k, v]) => h('tr', null, h('th', null, t(k)), h('td', null, v || '—'))))))];
}

function diagnoseTab(s) {
  const f = form(s.id);
  const d = resultOf(s.id, 'diagnose');
  const controls = h('div', { class: 'card row' },
    h('label', { class: 'field' }, h('span', null, t('seconds')), h('input', { id: 'seconds', inputmode: 'numeric', value: f.seconds, oninput: (e) => { f.seconds = e.target.value.replace(/\D/g, '').slice(0, 2); } })),
    h('label', { class: 'field grow' }, h('span', null, t('peer')), h('input', { id: 'peer', value: f.peer, placeholder: 'db.internal:5432', oninput: (e) => { f.peer = e.target.value.trim(); } })),
    actionButton(s.id, 'diagnose', t('run'), () => ({ seconds: Number(f.seconds) || 5, peer: f.peer })));
  const out = [controls, failure(s.id, 'diagnose'), progress(s.id, 'diagnose')];
  if (!d) return out;
  const hot = (value, warn) => (value >= warn ? 'var(--serious)' : 'var(--accent)');
  out.push(h('div', { class: 'grid' },
    tile(d.cpu_busy_percent.toFixed(0) + '%', t('cpuBusy'), d.cpu_busy_percent / 100, hot(d.cpu_busy_percent, 85)),
    tile(d.iowait_percent.toFixed(1) + '%', t('iowait'), d.iowait_percent / 100, hot(d.iowait_percent, 10)),
    tile(d.steal_percent.toFixed(1) + '%', t('steal'), d.steal_percent / 100, hot(d.steal_percent, 5)),
    tile(d.memory_available_percent.toFixed(0) + '%', t('memFree'), d.memory_available_percent / 100, d.memory_available_percent < 10 ? 'var(--critical)' : 'var(--accent)'),
    d.tcp_retransmit_percent === null ? null : tile(d.tcp_retransmit_percent.toFixed(2) + '%', t('retrans'))));
  out.push(card(t('findings'), d.findings.length ? h('div', null, d.findings.map((x) => finding(x.level.toLowerCase(), x.text, x.area + ' · ' + x.next))) : h('p', { class: 'muted' }, t('nothing')),
    d.peer ? h('p', null, `${d.peer.address}: ${d.peer.median_ms?.toFixed(2) ?? '—'} ms ±${d.peer.jitter_ms?.toFixed(2) ?? '—'}, ${d.peer.failed}/${d.peer.attempts} ✗`) : null));
  const processes = (list, key, unit) => barList(list.map((p) => ({ label: p.name + ' (' + p.pid + ')', value: p[key], text: p[key].toFixed(0) + unit })));
  out.push(h('div', { class: 'grid wide' },
    d.top_cpu.length ? card(t('topCpu'), processes(d.top_cpu, 'cpu_percent', '%')) : null,
    d.top_memory.length ? card(t('topMem'), processes(d.top_memory, 'rss_mib', ' MiB')) : null,
    d.top_containers.length ? card(t('topContainers'), barList(d.top_containers.map((c) => ({ label: c.id, value: c.cpu_percent, text: c.cpu_percent.toFixed(0) + '%' + (c.throttled_percent > 0 ? ` · ${c.throttled_percent.toFixed(0)}% ${t('throttled')}` : '') })))) : null,
    d.disks.length ? card(t('disks'), h('table', null, h('tr', null, h('th', null, t('device')), h('th', { class: 'num' }, 'IOPS'), h('th', { class: 'num' }, t('waitMs')), h('th', { class: 'num' }, t('busy'))),
      d.disks.map((x) => h('tr', null, h('td', null, x.name), h('td', { class: 'num' }, x.iops.toFixed(0)), h('td', { class: 'num' }, x.wait_ms.toFixed(1)), h('td', { class: 'num' }, x.busy_percent.toFixed(0)))))) : null));
  return out;
}

function updatesTab(s) {
  const f = form(s.id);
  const result = resultOf(s.id, 'updates');
  const controls = h('div', { class: 'row' },
    actionButton(s.id, 'updates', t('loadUpdates')),
    h('button', { title: t('refreshNote'), disabled: isBusy(s.id, 'refresh'), onclick: async () => { await start('refresh', [s.id]); start('updates', [s.id]); } }, t('refreshIndexes')));
  const out = [controls, failure(s.id, 'updates'), failure(s.id, 'refresh'), failure(s.id, 'preview-upgrade'), failure(s.id, 'upgrade'),
    progress(s.id, 'updates'), progress(s.id, 'refresh'), progress(s.id, 'preview-upgrade'), progress(s.id, 'upgrade')];
  const done = resultOf(s.id, 'upgrade');
  if (done) out.push(card(t('results'), h('pre', null, done.text)));
  if (!result) return out;
  const list = result.packages;
  if (result.reboot_required) out.push(h('div', { class: 'banner' }, t('reboot')));
  if (!list.length) return out.concat(h('div', { class: 'card empty' }, t('upToDate')));
  const names = () => list.map((p) => p.name).filter((n) => f.chosen.has(n));
  const security = list.filter((p) => p.security).length;
  const busy = isBusy(s.id, 'upgrade') || isBusy(s.id, 'preview-upgrade');
  const button = (label, params, disabled, cls) => h('button', { class: cls, disabled: busy || disabled, onclick: () => upgrade([s.id], params) }, label);
  out.push(h('div', { class: 'card stack' },
    h('div', { class: 'row' },
      button(t('installAll') + ` (${list.length})`, () => ({ mode: 'all' }), false, 'primary'),
      button(t('installSecurity') + ` (${security})`, () => ({ mode: 'security' }), !security),
      button(t('installSelected') + ` (${names().length})`, () => ({ mode: 'selected', packages: names() }), !names().length),
      button(t('installExcept'), () => ({ mode: 'selected', packages: list.map((p) => p.name).filter((n) => !f.chosen.has(n)), skip: names() }), !names().length || names().length === list.length),
      h('span', { class: 'spacer' }),
      h('button', { class: 'small', onclick: () => { f.chosen = new Set(list.filter((p) => p.security).map((p) => p.name)); render(); } }, t('selectSecurity')),
      h('button', { class: 'small', onclick: () => { f.chosen.clear(); render(); } }, t('clear'))),
    h('div', { class: 'scroll', id: 'packages' }, h('table', null,
      h('tr', null, h('th'), h('th', null, t('pkg')), h('th', null, t('from')), h('th', null, t('to')), h('th')),
      list.map((p) => h('tr', null,
        h('td', null, h('input', { type: 'checkbox', id: 'pkg-' + p.name, checked: f.chosen.has(p.name), onchange: (e) => { e.target.checked ? f.chosen.add(p.name) : f.chosen.delete(p.name); render(); } })),
        h('td', null, p.name), h('td', { class: 'mono small muted' }, p.old), h('td', { class: 'mono small' }, p.new),
        h('td', null, p.security ? badge(t('security'), 'serious') : null)))))));
  return out;
}

/** Preview on every server, show what each would get, ask for the word, install. */
async function installPrograms(ids, names) {
  if (!ids.length || !names.length) return;
  toast(t('preparing'));
  const previews = await Promise.all(ids.map((id) => start('preview-programs', [id], { names })));
  const ready = ids.map((id, i) => ({ id, result: previews[i][0]?.state === 'done' ? previews[i][0].result : null })).filter((p) => p.result);
  const work = ready.filter((p) => p.result.plan.length);
  if (!work.length) {
    if (ready.length) toast(t('nothingToInstall'));
    return;
  }
  const line = (names) => (x) => x.name + '  ' + (x.old ? x.old + ' → ' + x.new : x.new + (names.includes(x.name) ? '' : ' (' + t('newDep') + ')'));
  const lines = h('div', { class: 'stack' }, ready.map(({ id, result: r }) => h('div', { class: 'stack' },
    h('h3', null, serverById(id)?.name + (r.plan.length ? ' — ' + t('toInstall', { n: r.plan.length }) : '')),
    r.plan.length ? h('pre', null, r.plan.map(line(r.names)).join('\n')) : null,
    r.repositories.map((v) => h('div', { class: 'banner' }, h('div', null, t('connectsRepo', { name: v.name }), h('div', { class: 'mono small' }, v.url)))),
    r.snaps.map((name) => h('div', { class: 'banner' }, t('snapNote', { name }))),
    r.installed.length ? h('div', { class: 'muted small' }, t('alreadyThere', { list: r.installed.join(', ') })) : null,
    r.unavailable.length ? h('div', { class: 'muted small' }, t('notOffered', { list: r.unavailable.join(', ') })) : null)),
  h('p', { class: 'muted small' }, t('programsNote')));
  consent({ words: ['INSTALL'], lines, ids: work.map((p) => p.id), run: async (words) => {
    ui.bulk = { action: 'install', ids: work.map((p) => p.id) };
    // The server installs only if the packages and repositories are still the ones shown.
    const done = await Promise.all(work.map((p) => start('install', [p.id], {
      names: p.result.names, plan: p.result.plan, repositories: p.result.repositories.map((v) => v.pin),
    }, words)));
    const stale = work.filter((p, i) => done[i][0]?.kind === 'stale-plan').map((p) => p.id);
    work.forEach((p, i) => {
      if (done[i][0]?.state === 'done') p.result.names.forEach((n) => { form(p.id).programs.delete(n); ui.bulkPrograms.delete(n); });
      start('programs', [p.id]); start('overview', [p.id]);
    });
    if (stale.length) { toast(t('planChanged')); installPrograms(stale, names); }
  } });
}

/** The catalogue with tick boxes, grouped as `tw` sends it. */
function catalogueList(prefix, entries, chosen) {
  const categories = [...new Set(entries.map((e) => e.category))];
  return categories.map((category) => {
    const inside = entries.filter((e) => e.category === category);
    const missing = inside.filter((e) => !e.installed);
    return h('section', { class: 'card stack' },
      h('div', { class: 'row' }, h('h3', null, I18N[lang]['c_' + category] || category), h('span', { class: 'spacer' }),
        h('button', { class: 'small', disabled: !missing.length, onclick: () => { missing.forEach((e) => chosen.add(e.name)); render(); } }, t('tickCategory'))),
      h('div', null, inside.map((e) => h('label', { class: 'program' + (e.installed ? ' done' : '') },
        e.installed
          ? h('span', { class: 'tick', title: t('installed'), 'aria-label': t('installed') }, '✓')
          : h('input', { type: 'checkbox', id: prefix + e.name, checked: chosen.has(e.name), onchange: (ev) => { ev.target.checked ? chosen.add(e.name) : chosen.delete(e.name); render(); } }),
        h('strong', null, e.name),
        h('span', { class: 'muted small about' }, e.about),
        h('span', { class: 'row' }, e.note ? badge(e.note) : null, e.source && !e.installed ? badge(t('fromMaker', { name: e.source }), 'warn') : null)))));
  });
}

function catalogueBar(entries, chosen, busy, install) {
  // Ticks for programs that are no longer offered or are installed by now do not count.
  const names = entries.filter((e) => !e.installed && chosen.has(e.name)).map((e) => e.name);
  return h('div', { class: 'card row sticky' },
    h('span', null, t('installedOf', { n: entries.filter((e) => e.installed).length, m: entries.length })),
    badge(t('ticked', { n: names.length }), names.length ? 'good' : ''),
    h('span', { class: 'spacer' }),
    h('button', { class: 'small', disabled: !chosen.size, onclick: () => { chosen.clear(); render(); } }, t('clear')),
    h('button', { class: 'primary', disabled: !names.length || busy, onclick: () => install(names) }, t('install') + ` (${names.length})`));
}

function programsTab(s) {
  const f = form(s.id);
  const list = resultOf(s.id, 'programs');
  const actions = ['programs', 'refresh', 'preview-programs', 'install'];
  const out = [h('div', { class: 'row' },
    actionButton(s.id, 'programs', t('loadCatalogue')),
    h('button', { title: t('refreshNote'), disabled: isBusy(s.id, 'refresh'), onclick: async () => { await start('refresh', [s.id]); start('programs', [s.id]); } }, t('refreshIndexes'))),
  actions.map((a) => failure(s.id, a)), actions.map((a) => progress(s.id, a))];
  const done = resultOf(s.id, 'install');
  if (done) out.push(card(t('results'), h('pre', null, done.text), h('p', { class: 'muted small' }, t('restartHint'))));
  if (!list) return out;
  const busy = isBusy(s.id, 'install') || isBusy(s.id, 'preview-programs');
  out.push(catalogueBar(list, f.programs, busy, (names) => installPrograms([s.id], names)),
    h('p', { class: 'muted small' }, t('programsNote')), catalogueList('prog-', list, f.programs));
  return out;
}

/** One catalogue for several servers: what each offers and has. */
function bulkCatalogue(ids) {
  const loaded = ids.filter((id) => resultOf(id, 'programs'));
  if (!loaded.length) return null;
  const merged = new Map();
  const categories = [];
  for (const id of loaded) {
    for (const e of resultOf(id, 'programs')) {
      if (!categories.includes(e.category)) categories.push(e.category);
      const m = merged.get(e.name) || { ...e, have: 0, offered: 0 };
      m.offered += 1;
      m.have += e.installed ? 1 : 0;
      merged.set(e.name, m);
    }
  }
  const entries = [...merged.values()].map((m) => ({
    ...m,
    installed: m.have === m.offered,
    note: [m.have && m.have < m.offered ? t('haveOn', { n: m.have, m: m.offered }) : '', m.offered < loaded.length ? t('offeredOn', { n: m.offered, m: loaded.length }) : ''].filter(Boolean).join(', '),
  })).sort((a, b) => categories.indexOf(a.category) - categories.indexOf(b.category));
  const busy = loaded.some((id) => isBusy(id, 'install') || isBusy(id, 'preview-programs'));
  return h('div', { class: 'stack' },
    catalogueBar(entries, ui.bulkPrograms, busy, (names) => installPrograms(loaded, names)),
    h('p', { class: 'muted small' }, t('programsNote')), catalogueList('bulk-prog-', entries, ui.bulkPrograms));
}

function securityTab(s) {
  const fixes = resultOf(s.id, 'fixes');
  const out = [h('div', { class: 'row' }, actionButton(s.id, 'fixes', t('load'))), failure(s.id, 'fixes'), failure(s.id, 'fix-apply'), failure(s.id, 'fix-confirm'), failure(s.id, 'fix-rollback'), progress(s.id, 'fixes'), progress(s.id, 'fix-apply')];
  if (!fixes) return out;
  out.push(h('div', { class: 'grid wide' }, fixes.map((x) => card(x.title,
    h('div', { class: 'row' }, badge(x.id), x.met ? badge('✓ ' + t('condMet'), 'good') : badge('▲ ' + t('condNot'), 'warn')),
    x.met ? null : h('div', { class: 'muted small' }, x.reason),
    h('div', { class: 'small' }, h('strong', null, t('effect') + ': '), x.effect),
    h('div', { class: 'small' }, h('strong', null, t('risk') + ': '), x.risk),
    h('details', { id: 'fix-' + x.id }, h('summary', { class: 'muted small' }, t('preview')), h('pre', null, x.preview)),
    h('div', { class: 'row' }, h('button', { class: 'primary', disabled: !x.met || isBusy(s.id, 'fix-apply'), onclick: () => applyFix([s.id], x.id) }, t('apply')))))));
  return out;
}

const verdictLook = { better: ['good', '▲'], worse: ['critical', '▼'], 'no difference': ['', '='], unconfirmed: ['warn', '?'] };
function verdictBadge(verdict) {
  const [kind, icon] = verdictLook[verdict] || ['warn', '?'];
  const key = verdict === 'no difference' ? 'nodiff' : verdict;
  return badge(icon + ' ' + t(key), kind);
}
function comparison(data) {
  const metrics = [{ name: 'CPU', unit: 'ops/s', before: data.before.operations_per_second, after: data.after.operations_per_second }];
  for (const tool of data.after.tools) {
    const old = data.before.tools.find((x) => x.tool === tool.tool && x.target === tool.target);
    if (!tool.stats || !old?.stats) continue;
    metrics.push({ name: tool.tool, unit: tool.stats.unit, before: old.stats.median, after: tool.stats.median });
    for (const p of ['95', '99']) {
      const key = `median_p${p}_us`;
      if (old.stats[key] !== null && tool.stats[key] !== null) metrics.push({ name: `${tool.tool} p${p}`, unit: 'µs', before: old.stats[key], after: tool.stats[key] });
    }
  }
  const number = (v) => v.toLocaleString(lang === 'ru' ? 'ru-RU' : 'en-GB', { maximumFractionDigits: 2 });
  return h('div', { class: 'stack' },
    h('div', { class: 'legend' }, [['var(--before)', t('before')], ['var(--after)', t('after')]].map(([color, label]) => { const key = h('i'); key.style.background = color; return h('span', null, key, label); })),
    h('div', { class: 'grid wide' }, metrics.map((m) => {
      const max = Math.max(m.before, m.after, 1e-9);
      const change = m.before ? ((m.after - m.before) / m.before) * 100 : 0;
      return h('div', { class: 'tile stack' },
        h('div', { class: 'row' }, h('strong', null, m.name), h('span', { class: 'muted small' }, m.unit), h('span', { class: 'spacer' }), data.verdicts[m.name] ? verdictBadge(data.verdicts[m.name]) : null),
        h('div', { class: 'bars' }, [['before', m.before, 'var(--before)'], ['after', m.after, 'var(--after)']].map(([key, value, color]) => [
          h('span', { class: 'small muted' }, t(key)), h('span', { title: number(value) + ' ' + m.unit }, bar(value / max, color)), h('span', { class: 'value' }, number(value))])),
        h('div', { class: 'muted small' }, (change >= 0 ? '+' : '') + change.toFixed(1) + '%'));
    })),
    data.issues.length ? h('div', { class: 'banner' }, h('div', null, h('strong', null, t('notes')), data.issues.map((i) => h('div', { class: 'small' }, i)))) : null);
}

function tuneTab(s) {
  const f = form(s.id);
  const plan = resultOf(s.id, 'plan');
  const current = plan && plan.profile === f.profile ? plan : null;
  const applied = f.applied;
  const pending = (ui.data.pending || []).find((p) => p.server === s.id && p.kind === 'net');
  const expired = !!applied && f.needsConfirm && !pending;
  const hasBaseline = current?.baseline || resultOf(s.id, 'measure') !== null && !f.applied;
  const comparisonData = resultOf(s.id, 'compare');
  const stage = comparisonData && applied ? 5 : f.measuredAfter ? 5 : applied ? (pending ? 3 : 4) : current?.items.length ? (hasBaseline ? 2 : 1) : 0;
  const out = [h('div', { class: 'steps' }, [1, 2, 3, 4, 5, 6].map((n, i) => h('div', { class: 'step ' + (i < stage ? 'done' : i === stage ? 'now' : '') }, t('s' + n))))];
  const select = h('select', { id: 'profile', class: 'inline', disabled: !!applied, onchange: (e) => { f.profile = e.target.value; render(); } },
    ['common', 'web', 'database', 'blockchain', 'low-latency', 'files'].map((p) => h('option', { value: p }, t('p_' + p))));
  select.value = f.profile;
  out.push(h('div', { class: 'card row' }, h('span', null, t('profile')), select, actionButton(s.id, 'plan', t('showPlan'), () => ({ profile: f.profile }))));
  out.push(...['plan', 'measure', 'apply', 'compare'].flatMap((a) => [failure(s.id, a), progress(s.id, a)]));
  if (current) {
    out.push(card(null, current.items.length ? h('div', { class: 'scroll', id: 'plan' }, h('table', null,
      h('tr', null, h('th', null, t('setting')), h('th', null, t('change')), h('th', null, t('why')), h('th', null, t('risk'))),
      current.items.map((i) => h('tr', null, h('td', { class: 'mono small' }, i.key, i.reboot_required ? h('div', null, badge(t('needsReboot'), 'warn')) : null),
        h('td', { class: 'mono small' }, i.current + ' → ' + i.proposed), h('td', { class: 'small' }, i.summary), h('td', { class: 'small muted' }, i.risk))))) : h('p', null, t('emptyPlan')),
      h('details', { id: 'fullplan' }, h('summary', { class: 'muted small' }, t('fullPlan')), h('pre', null, current.text))));
  }
  const measure = async (after) => {
    consent({ words: ['MEASURE'], lines: h('div', { class: 'banner' }, t('measureWarn')), ids: [s.id], run: async (words) => {
      const [job] = await start('measure', [s.id], { after }, words);
      if (job?.state !== 'done') return;
      if (after) { f.measuredAfter = true; start('compare', [s.id]); } else start('plan', [s.id], { profile: f.profile });
      render();
    } });
  };
  if (current && !applied && current.items.length) {
    const reboot = current.items.some((i) => i.reboot_required);
    out.push(card(null,
      h('p', { class: 'muted' }, hasBaseline ? t('hasBaseline') : t('noBaseline')),
      h('div', { class: 'row' },
        h('button', { class: hasBaseline ? '' : 'primary', disabled: isBusy(s.id, 'measure'), onclick: () => measure(false) }, t('measureBefore')),
        h('button', { class: 'primary', disabled: !hasBaseline || isBusy(s.id, 'apply'), onclick: () => consent({
          words: reboot ? ['APPLY', 'WITH REBOOT'] : ['APPLY'], ids: [s.id], danger: true,
          lines: h('div', { class: 'stack' }, h('pre', null, current.pins.join('\n')), h('div', { class: 'banner' }, t('applyWarn'))),
          run: async (words) => {
            const [job] = await start('apply', [s.id], { profile: f.profile, pins: current.pins, reboot }, words);
            if (job?.state === 'done') { f.applied = job.result.id; f.needsConfirm = job.result.needs_confirm; f.measuredAfter = false; f.finished = false; delete ui.jobs[s.id].compare; render(); }
            else start('plan', [s.id], { profile: f.profile });
          },
        }) }, t('applyPlan')))));
  }
  if (expired) {
    out.push(h('div', { class: 'banner error' }, h('div', { class: 'grow' }, t('expired', { id: applied })),
      h('button', { onclick: () => { f.applied = null; f.needsConfirm = false; start('history', [s.id]); ui.tab = 'history'; render(); } }, t('t_history'))));
  } else if (applied) {
    out.push(card(null, h('p', null, t('applied', { id: applied })),
      h('div', { class: 'row' },
        h('button', { class: 'primary', disabled: !!pending || isBusy(s.id, 'measure'), onclick: () => measure(true) }, t('measureAfter')),
        h('button', { disabled: !!pending, onclick: () => { f.applied = null; f.measuredAfter = false; f.finished = true; toast(t('kept'), 'good'); render(); } }, t('keep')),
        h('button', { class: 'danger', onclick: () => rollback(s.id, 'net', applied) }, t('rollback')))));
  }
  if (comparisonData && (f.measuredAfter || f.finished)) out.push(card(t('s6'), comparison(comparisonData)));
  if (!applied && current?.baseline) out.push(h('div', { class: 'row' }, actionButton(s.id, 'compare', t('compare'), {}, { class: 'small' })), comparisonData && !f.measuredAfter && !f.finished ? card(t('s6'), comparison(comparisonData)) : null);
  return out;
}

function servicesTab(s) {
  const f = form(s.id);
  const result = resultOf(s.id, 'services');
  const out = [h('div', { class: 'row' }, actionButton(s.id, 'services', t('load'))), failure(s.id, 'services'), failure(s.id, 'restart'), progress(s.id, 'services'), progress(s.id, 'restart')];
  if (!result) return out;
  if (result.error) return out.concat(h('div', { class: 'banner' }, t('needrestartMissing') + ' ' + result.error));
  if (!result.services.length) return out.concat(h('div', { class: 'card empty' }, t('noServices')));
  const chosen = result.services.map((x) => x.name).filter((n) => f.services.has(n));
  out.push(card(t('services'), h('table', null, result.services.map((x) => h('tr', null,
    h('td', null, h('input', { type: 'checkbox', id: 'svc-' + x.name, disabled: !x.may_restart, checked: f.services.has(x.name), onchange: (e) => { e.target.checked ? f.services.add(x.name) : f.services.delete(x.name); render(); } })),
    h('td', { class: 'mono' }, x.name), h('td', { class: 'muted small' }, x.may_restart ? '' : t('notRestartable'))))),
    h('div', { class: 'row' }, h('button', { class: 'primary', disabled: !chosen.length, onclick: () => consent({
      words: ['RESTART'], ids: [s.id], danger: true, lines: h('div', { class: 'stack' }, h('pre', null, chosen.join('\n')), h('p', null, t('restartWarn'))),
      run: async (words) => { const [job] = await start('restart', [s.id], { services: chosen }, words); if (job?.state === 'done') toast(outcome(job), 'good'); f.services.clear(); start('services', [s.id]); },
    }) }, t('restart')))));
  return out;
}

function containersTab(s) {
  const r = resultOf(s.id, 'containers');
  const out = [h('div', { class: 'row' }, actionButton(s.id, 'containers', t('load'))), failure(s.id, 'containers'), progress(s.id, 'containers')];
  if (!r) return out;
  out.push(card(t('advice'), r.advice.length ? h('div', null, r.advice.map((a) => finding('warn', a))) : h('p', { class: 'muted' }, t('noAdvice'))));
  if (r.containers.length) out.push(card(t('containers') + ' (' + r.containers.length + ')', h('div', { class: 'scroll' }, h('table', null,
    h('tr', null, h('th', null, t('name')), h('th', { class: 'num' }, t('health')), h('th', { class: 'num' }, t('limit')), h('th', { class: 'num' }, t('restarts'))),
    r.containers.map((c) => h('tr', null, h('td', null, c.name), h('td', { class: 'num' }, c.health_interval ?? '—'), h('td', { class: 'num' }, c.memory_limit ? (c.memory_limit / 1048576).toFixed(0) + ' MiB' : t('none')), h('td', { class: 'num' }, c.restarts)))))));
  return out;
}

function historyTab(s) {
  const list = resultOf(s.id, 'history') || ui.overview[s.id]?.value?.history;
  const out = [h('div', { class: 'row' }, actionButton(s.id, 'history', t('load'))), failure(s.id, 'history'), failure(s.id, 'rollback'), failure(s.id, 'fix-rollback'), progress(s.id, 'history')];
  if (!list) return out;
  if (!list.length) return out.concat(h('div', { class: 'card empty' }, t('noHistory')));
  const undoable = (c) => ['applied', 'confirmed', 'rollback_failed'].includes(c.state);
  out.push(card(t('history'), h('table', null,
    h('tr', null, h('th', null, t('when')), h('th', null, t('what')), h('th', null, t('state')), h('th')),
    list.map((c) => h('tr', null, h('td', { class: 'small' }, stamp(c.unix_time)), h('td', { class: 'mono small' }, c.what.join(', ')), h('td', null, badge(c.state, undoable(c) ? 'good' : '')),
      h('td', null, undoable(c) ? h('button', { class: 'small danger', onclick: () => rollback(s.id, c.kind === 'Fix' ? 'fix' : 'net', c.id) }, t('undo')) : null))))));
  return out;
}

function download(name, text) {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/html' }));
  h('a', { href: url, download: name }).click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function reportTab(s) {
  const f = form(s.id);
  const report = resultOf(s.id, 'report');
  const select = h('select', { id: 'report-profile', class: 'inline', onchange: (e) => { f.profile = e.target.value; render(); } },
    ['common', 'web', 'database', 'blockchain', 'low-latency', 'files'].map((p) => h('option', { value: p }, t('p_' + p))));
  select.value = f.profile;
  const out = [card(t('report'), h('p', { class: 'muted small' }, t('reportNote')),
    h('div', { class: 'row' }, select, actionButton(s.id, 'report', t('makeReport'), () => ({ profile: f.profile })),
      report ? h('button', { onclick: () => download(`tunewright-${s.host}-${new Date().toISOString().slice(0, 10)}.html`, report.html) }, '↓ ' + t('download')) : null),
    failure(s.id, 'report'), progress(s.id, 'report'))];
  for (const action of ['latency', 'node']) {
    const result = resultOf(s.id, action);
    out.push(card(t(action), h('div', { class: 'row' }, actionButton(s.id, action, t('run'), {}, { class: '' })), failure(s.id, action), progress(s.id, action), result ? h('pre', null, result.text) : null));
  }
  return out;
}

const TABS = { overview: overviewTab, diagnose: diagnoseTab, updates: updatesTab, programs: programsTab, security: securityTab, tune: tuneTab, services: servicesTab, containers: containersTab, history: historyTab, report: reportTab };

function summaryBadges(s) {
  const x = s.summary;
  if (!x) return null;
  return h('div', { class: 'row small' },
    x.problems ? badge('! ' + x.problems, 'critical') : x.warnings ? badge('▲ ' + x.warnings, 'warn') : badge('✓', 'good'),
    x.security ? badge(x.security + ' ' + t('security'), 'serious') : x.updates ? badge('↑ ' + x.updates) : null,
    x.reboot ? badge('⟳ ' + t('reboot'), 'warn') : null);
}

function sidebar() {
  const groups = [...new Set(servers().map((s) => s.group).filter(Boolean))].sort();
  if (ui.group && !groups.includes(ui.group)) ui.group = null;
  const visible = servers().filter((s) => !ui.group || s.group === ui.group);
  const allChecked = visible.length > 0 && visible.every((s) => ui.checked.has(s.id));
  return h('aside', { class: 'card stack' },
    h('div', { class: 'row' },
      h('input', { type: 'checkbox', id: 'check-all', checked: allChecked, 'aria-label': t('all'), onchange: (e) => { visible.forEach((s) => (e.target.checked ? ui.checked.add(s.id) : ui.checked.delete(s.id))); render(); } }),
      h('h3', null, t('servers')), h('span', { class: 'spacer' }),
      h('button', { class: 'small primary', onclick: () => serverDialog(null) }, t('add'))),
    groups.length ? h('div', { class: 'row' }, [null, ...groups].map((g) => h('button', { class: 'chip ' + (ui.group === g ? 'on' : ''), onclick: () => {
      ui.group = g;
      ui.checked = new Set(g ? servers().filter((s) => s.group === g).map((s) => s.id) : []);
      render();
    } }, g || t('all')))) : null,
    visible.length ? h('div', null, visible.map((s) => h('div', { class: 'server ' + (ui.selected === s.id && ui.checked.size < 2 ? 'active' : ''), tabindex: 0,
      onclick: (e) => { if (e.target.tagName === 'INPUT') return; ui.selected = s.id; ui.checked.clear(); render(); },
      onkeydown: (e) => { if (e.key === 'Enter') { ui.selected = s.id; ui.checked.clear(); render(); } } },
    h('input', { type: 'checkbox', id: 'check-' + s.id, checked: ui.checked.has(s.id), 'aria-label': s.name, onchange: (e) => { e.target.checked ? ui.checked.add(s.id) : ui.checked.delete(s.id); render(); } }),
    h('span', { class: 'dot ' + (anyBusy(s.id) ? 'busy' : s.state) }),
    h('div', { class: 'grow' }, h('div', { class: 'name' }, s.name), h('div', { class: 'muted small' }, `${s.user}@${s.host}${s.port ? ':' + s.port : ''}`), summaryBadges(s)))))
      : h('p', { class: 'muted' }, t('noServers')));
}

function bulkView() {
  const ids = servers().filter((s) => ui.checked.has(s.id)).map((s) => s.id);
  const run = (action, params) => { ui.catalogue = action === 'programs'; ui.bulk = { action, ids }; start(action, ids, params); render(); };
  const upgradeAll = (mode) => { ui.bulk = { action: 'upgrade', ids }; upgrade(ids, () => ({ mode })); };
  const working = (action) => ids.some((id) => isBusy(id, action));
  const fixSelect = h('select', { id: 'bulk-fix', class: 'inline' }, h('option', { value: '' }, t('fixAll')), ['auto-updates-on', 'firewall-ufw', 'ssh-password-off', 'ssh-root-login-off'].map((x) => h('option', { value: x }, x)));
  fixSelect.addEventListener('change', async () => {
    const fix = fixSelect.value;
    fixSelect.value = '';
    ui.bulk = { action: 'fix-apply', ids };
    await start('fixes', ids);
    const ready = ids.filter((id) => resultOf(id, 'fixes')?.find((f) => f.id === fix)?.met);
    ids.filter((id) => !ready.includes(id)).forEach((id) => toast(serverById(id)?.name + ': ' + (resultOf(id, 'fixes')?.find((f) => f.id === fix)?.reason || t('condNot'))));
    if (ready.length) applyFix(ready, fix);
  });
  const out = [h('h2', null, t('selected', { n: ids.length })),
    h('div', { class: 'card row' },
      h('button', { class: 'primary', disabled: working('overview'), onclick: () => run('overview') }, t('checkAll')),
      h('button', { disabled: working('diagnose'), onclick: () => run('diagnose', { seconds: 5 }) }, t('diagnoseAll')),
      h('button', { disabled: working('updates'), onclick: () => run('updates') }, t('listUpdates')),
      h('button', { title: t('refreshNote'), disabled: working('refresh'), onclick: () => run('refresh') }, t('refreshIndexes')),
      h('button', { disabled: working('preview-upgrade') || working('upgrade'), onclick: () => upgradeAll('security') }, t('securityAll')),
      h('button', { disabled: working('preview-upgrade') || working('upgrade'), onclick: () => upgradeAll('all') }, t('upgradeAll')),
      h('button', { disabled: working('programs'), onclick: () => run('programs') }, t('t_programs') + '…'),
      fixSelect)];
  const bulk = ui.bulk;
  out.push(h('div', { class: 'grid wide' }, ids.map((id) => {
    const s = serverById(id);
    const job = bulk && bulk.ids.includes(id) ? jobOf(id, bulk.action) : null;
    return h('section', { class: 'card stack' },
      h('div', { class: 'row' }, h('span', { class: 'dot ' + (anyBusy(id) ? 'busy' : s.state) }), h('strong', null, s.name), h('span', { class: 'spacer' }),
        h('button', { class: 'small', onclick: () => { ui.selected = id; ui.checked.clear(); render(); } }, t('open'))),
      summaryBadges(s),
      job && ['queued', 'running'].includes(job.state) ? jobStatus(job) : job ? h('div', { class: 'row' }, badge(t(job.state), job.state === 'done' ? 'good' : job.state === 'failed' ? 'critical' : '')) : null,
      job ? bulkResult(job) : (s.message ? h('div', { class: 'muted small' }, errorText(s.message)) : null));
  })));
  if (ui.catalogue) out.push(bulkCatalogue(ids));
  return out;
}

function bulkResult(job) {
  if (job.state === 'failed') return h('div', { class: 'small' }, job.error);
  if (job.state !== 'done') return job.tail ? h('div', { class: 'log' }, job.tail) : null;
  const r = job.result;
  if (job.action === 'programs') return h('p', { class: 'muted small' }, t('installedOf', { n: r.filter((e) => e.installed).length, m: r.length }));
  if (job.action === 'overview') return h('div', null, r.audit.filter((a) => a.severity === 'problem' || a.severity === 'warn').map((a) => finding(a.severity, a.text)));
  if (job.action === 'diagnose') return r.findings.length ? h('div', null, r.findings.map((x) => finding(x.level.toLowerCase(), x.text))) : h('p', { class: 'muted small' }, t('nothing'));
  if (job.action === 'updates') return h('pre', null, r.packages.length ? r.packages.map((p) => (p.security ? '! ' : '  ') + p.name + ' ' + p.new).join('\n') : t('upToDate'));
  if (r.text !== undefined) return h('pre', null, r.text);
  return null;
}

function mainView() {
  if (!servers().length) return h('div', { class: 'card empty stack' }, h('h2', null, t('noServers')), h('p', null, t('addFirst')), h('div', null, h('button', { class: 'primary', onclick: () => serverDialog(null) }, t('add'))));
  if (ui.checked.size > 1) return h('main', { class: 'stack' }, pendingBanners(), bulkView());
  if (ui.checked.size === 1) ui.selected = [...ui.checked][0];
  const s = serverById(ui.selected) || servers()[0];
  ui.selected = s.id;
  return h('main', { class: 'stack' }, pendingBanners(),
    h('div', { class: 'row' },
      h('div', null, h('h2', null, s.name), h('div', { class: 'muted small' }, [`${s.user}@${s.host}`, s.probe?.os, s.probe?.arch].filter(Boolean).join(' · '))),
      h('span', { class: 'spacer' }),
      h('button', { class: 'small', onclick: () => serverDialog(s) }, t('edit')),
      h('button', { class: 'small danger', onclick: () => modal(t('remove'), h('p', null, t('removeAsk')), (close) => [
        h('button', { onclick: close }, t('cancel')),
        h('button', { class: 'danger', onclick: async () => { close(); await api('/api/remove', { id: s.id }); ui.selected = null; ui.checked.delete(s.id); poll(); } }, t('remove')),
      ]) }, t('remove'))),
    // The failed action below says the same, so it is not repeated.
    (s.state === 'error' || s.state === 'hostkey') && !(ui.tab === 'overview' && jobOf(s.id, 'overview')?.state === 'failed') ? h('div', { class: 'banner error' }, errorText(s.message)) : null,
    h('nav', { class: 'tabs' }, Object.keys(TABS).map((key) => h('button', { class: ui.tab === key ? 'on' : '', onclick: () => { ui.tab = key; render(); } }, t('t_' + key)))),
    h('div', { class: 'stack' }, TABS[ui.tab](s)));
}

/** Rebuilds the page only when something shown has changed, keeping focus and scrolling. */
function render(force) {
  if (!ui.data || ui.stopped) return;
  document.documentElement.lang = lang;
  const app = document.getElementById('app');
  const tree = [
    h('header', null, h('div', { class: 'logo' }, 'tw'), h('div', null, h('div', { class: 'title' }, 'Tunewright'), h('div', { class: 'muted small subtitle' }, t('subtitle'))),
      h('span', { class: 'spacer' }),
      ['ru', 'en'].map((code) => h('button', { class: 'chip ' + (lang === code ? 'on' : ''), onclick: () => { lang = code; try { localStorage.setItem('twc-lang', code); } catch (e) { /* kept for this visit */ } render(true); } }, code.toUpperCase())),
      h('button', { class: 'ghost', onclick: settingsDialog }, '⚙ ' + t('settings')),
      h('button', { class: 'ghost', onclick: quit }, t('quit'))),
    h('div', { class: 'columns' }, sidebar(), mainView()),
  ];
  const draft = h('div', null, tree);
  // `checked` and `value` are properties, so they are added to the comparison by hand.
  const inputs = [...draft.querySelectorAll('input, select')].map((i) => `${i.checked}${i.value}${i.disabled}`).join();
  const key = draft.innerHTML + inputs;
  if (!force && key === ui.seen) return tick();
  ui.seen = key;
  const focused = document.activeElement?.id;
  const caret = document.activeElement?.selectionStart;
  const scrolls = [...app.querySelectorAll('.scroll[id], pre')].map((n) => n.scrollTop);
  const open = [...app.querySelectorAll('details[open][id]')].map((n) => n.id);
  app.replaceChildren(...draft.childNodes);
  tick();
  app.querySelectorAll('.scroll[id], pre').forEach((n, i) => { n.scrollTop = scrolls[i] || 0; });
  open.forEach((id) => { const d = document.getElementById(id); if (d) d.open = true; });
  app.querySelectorAll('.log').forEach((n) => { n.scrollTop = n.scrollHeight; });
  if (focused) {
    const node = document.getElementById(focused);
    if (node) { node.focus(); try { if (caret !== undefined) node.setSelectionRange(caret, caret); } catch (e) { /* not a text field */ } }
  }
}

function tick() {
  for (const node of document.querySelectorAll('.elapsed')) {
    const since = Number(node.dataset.since);
    const text = since ? t('sec', { n: Math.max(0, ui.data.now - since) }) : '';
    if (node.textContent !== text) node.textContent = text;
  }
  for (const node of document.querySelectorAll('.countdown')) {
    const left = Math.max(0, Number(node.dataset.deadline) - ui.data.now);
    const text = Math.floor(left / 60) + ':' + String(left % 60).padStart(2, '0');
    if (node.textContent !== text) node.textContent = text;
  }
}

async function quit() {
  try { await api('/api/quit'); } catch (e) { /* the program may stop before answering */ }
  ui.stopped = true;
  document.getElementById('app').replaceChildren(h('div', { class: 'empty' }, t('quitDone')));
}

poll();
setInterval(poll, 1000);
