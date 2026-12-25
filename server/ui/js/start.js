ndsInit();
Promise.allSettled([loadPlatforms(), teamScopeReady()]).then(() => { tab(location.hash.replace('#', '') || 'ov'); scRestore(); setInterval(poll, 3000, true); wxSSE(); entSummaryLoad().then(() => { if (view === 'tm' && tm) tmRender(); }).catch(() => {}); setTimeout(() => requestIdleCallback(warmPages), 3000); });
