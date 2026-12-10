UPDATE items SET blocking = 1 WHERE laposte_mid IS NOT NULL AND lane = 'soon' AND state IN ('open', 'selected');
