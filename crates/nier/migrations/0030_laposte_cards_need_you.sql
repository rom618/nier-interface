UPDATE items SET blocking = 1 WHERE laposte_mid IS NOT NULL AND lane IS NULL AND state IN ('open', 'selected');
