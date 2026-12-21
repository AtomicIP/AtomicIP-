const {
  normalizePreferences,
  filterNotificationsForUser
} = require('../notifications/notificationPreferences');

// Regression tests for #1454: preferences returned as a Map must be honoured
// when filtering notifications, so opted-out users receive zero deliveries.
describe('filterNotificationsForUser — opt-outs (#1454)', () => {
  const preferences = normalizePreferences([
    { userId: 'opted-out', email: false, push: false },
    { userId: 'partial', email: false, push: true }
  ]);

  test('user who opted out of email and push receives zero deliveries', () => {
    const notifications = [
      { id: 1, userId: 'opted-out', channel: 'email', category: 'alerts' },
      { id: 2, userId: 'opted-out', channel: 'push', category: 'alerts' },
      { id: 3, userId: 'opted-out', channel: 'sms', category: 'alerts' }
    ];

    expect(filterNotificationsForUser(notifications, preferences)).toEqual([]);
  });

  test('only disabled channels are dropped for a partially opted-out user', () => {
    const notifications = [
      { id: 1, userId: 'partial', channel: 'email', category: 'alerts' },
      { id: 2, userId: 'partial', channel: 'push', category: 'alerts' }
    ];

    const ids = filterNotificationsForUser(notifications, preferences).map((n) => n.id);
    expect(ids).toEqual([2]);
  });

  test('users without stored preferences keep default delivery', () => {
    const notifications = [{ id: 9, userId: 'unknown', channel: 'email' }];

    expect(filterNotificationsForUser(notifications, preferences)).toHaveLength(1);
  });

  test('plain-object preferences still work', () => {
    const plain = { 'opted-out': { email: false, push: false, sms: false, categories: [] } };
    const notifications = [{ id: 1, userId: 'opted-out', channel: 'email' }];

    expect(filterNotificationsForUser(notifications, plain)).toEqual([]);
  });
});
