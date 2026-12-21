// このファイルは nuage-i18n-types で自動生成される。手編集しないこと。

export type MessageArgs = {
	'api.poweroff.legacyUnavailableText': {}
	'app.audio.playErrorToast': { error: string }
	'app.controls.addGearAriaLabel': {}
	'app.controls.fitViewAriaLabel': {}
	'app.controls.placementAriaLabel': {}
	'app.loading.connectingText': {}
	'app.loading.loadingText': {}
	'app.tapConnect.cancelLabel': {}
	'app.tapConnect.hintText': {}
	'cable.deleteAriaLabel': {}
	'common.action.cancel': {}
	'common.action.dismiss': {}
	'common.action.retry': {}
	'common.browser': {}
	'common.httpErrorText': { status: string }
	'common.limiterValue': { value: string }
	'common.modBadge': { count: string }
	'common.networkErrorText': { detail: string }
	'common.node.inputTitle': {}
	'common.node.outputTitle': {}
	'common.port.inputUnsetText': {}
	'common.port.interfaceInText': { channel: string; device: string }
	'common.port.interfaceOutText': { channel: string; device: string }
	'common.port.missingInterfaceText': {}
	'common.port.outputUnsetText': {}
	'common.port.wavSampleText': { sample: string }
	'common.powerState.bypass': {}
	'common.powerState.listening': {}
	'common.powerState.off': {}
	'common.powerState.on': {}
	'common.systemState.fetchFailed': { detail: string }
	'common.systemState.loadErrorTitle': {}
	'common.systemState.loading': {}
	'common.unavailable': {}
	'common.unit.db': { value: string }
	'common.unit.dbNegativeInfinity': {}
	'common.unit.ms': { value: string }
	'common.wav': {}
	'developer.examples.galleryTitle': {}
	'developer.examples.title': {}
	'developer.metrics.subtitle': {}
	'developer.metrics.title': {}
	'developer.ssh.subtitle': {}
	'developer.ssh.title': {}
	'gearBrowser.groups.irSubtitle': {}
	'gearBrowser.groups.irTitle': {}
	'gearBrowser.searchEmpty': {}
	'gearBrowser.searchPlaceholder': {}
	'gearBrowser.title': {}
	'inspector.closeAriaLabel': {}
	'inspector.effect.presetsTitle': {}
	'inspector.footer.removeEffectAriaLabel': {}
	'inspector.footer.removeInputAriaLabel': {}
	'inspector.footer.removeOutputAriaLabel': {}
	'inspector.footer.schematicLabel': {}
	'inspector.input.originalWavLabel': {}
	'inspector.input.sampleLabel': {}
	'inspector.input.sampleOptionLabel': { duration: string; name: string }
	'inspector.input.samplePlaceholder': {}
	'inspector.input.underrunsText': { count: string }
	'inspector.missingEffectNote': {}
	'inspector.missingProductSubtitle': {}
	'inspector.output.ampFailuresWarningText': { count: string }
	'inspector.output.bufferLabel': {}
	'inspector.output.bufferStatsBufferingText': { bufferMs: string; underruns: string }
	'inspector.output.bufferStatsText': { bufferMs: string; underruns: string }
	'inspector.output.limiterWarningText': { db: string }
	'inspector.panelAriaLabel': { title: string }
	'inspector.port.inputLabel': {}
	'inspector.port.noInterfaceOptionLabel': {}
	'inspector.port.outputLabel': {}
	'inspector.port.unavailableNote': {}
	'inspector.port.unavailableOptionLabel': { portLabel: string }
	'inspector.port.unavailableWithReasonNote': { reason: string }
	'inspector.port.wavOptionLabel': {}
	'inspector.powerAriaLabel': { title: string }
	'live.addSongLabel': {}
	'live.appendLabel': {}
	'live.applyAllLabel': {}
	'live.assignLabel': {}
	'live.blueLabel': {}
	'live.boostLabel': {}
	'live.boostValueText': {}
	'live.ccLabel': { number: string }
	'live.changePatchText': {}
	'live.closeHoldLabel': {}
	'live.colorLabel': {}
	'live.confirmAllText': { name: string }
	'live.confirmPatchText': { name: string }
	'live.confirmSceneText': { name: string }
	'live.confirmSongText': { name: string }
	'live.confirmTitle': {}
	'live.confirmUsedText': { name: string; songs: string }
	'live.copyPatchLabel': {}
	'live.copySceneLabel': {}
	'live.countText': { count: string }
	'live.deletePatchLabel': {}
	'live.deleteSceneLabel': {}
	'live.deleteSongLabel': {}
	'live.deleteSwitchLabel': {}
	'live.downAriaLabel': {}
	'live.editLabel': {}
	'live.executeLabel': {}
	'live.feetLabel': {}
	'live.flowTitle': {}
	'live.globalLabel': {}
	'live.grayLabel': {}
	'live.greenLabel': {}
	'live.hideLabel': {}
	'live.holdLabel': { action: string }
	'live.inputHintNote': {}
	'live.inputTitle': {}
	'live.jumpLabel': { name: string }
	'live.learnLabel': {}
	'live.learningLabel': {}
	'live.localLabel': { name: string }
	'live.longLabel': {}
	'live.midiSubtitle': {}
	'live.midiTitle': {}
	'live.newPatchLabel': {}
	'live.nextSceneLabel': {}
	'live.nextSongLabel': {}
	'live.noneLabel': {}
	'live.orangeLabel': {}
	'live.orderTitle': {}
	'live.overrideText': { name: string }
	'live.patchDetailsTitle': {}
	'live.patchLabel': { name: string }
	'live.patchNameLabel': {}
	'live.patchTitle': {}
	'live.pickerTitle': {}
	'live.prevSceneLabel': {}
	'live.prevSongLabel': {}
	'live.redLabel': {}
	'live.removeStepAriaLabel': {}
	'live.restoreLabel': {}
	'live.retrySaveLabel': {}
	'live.saveFailedText': {}
	'live.sceneHintNote': {}
	'live.sceneNameLabel': {}
	'live.sceneTitle': {}
	'live.scenesTitle': { name: string }
	'live.selectSceneLabel': {}
	'live.setlistTitle': {}
	'live.shortLabel': {}
	'live.shortOnlyLabel': {}
	'live.songDetailsTitle': {}
	'live.songNameLabel': {}
	'live.songPatchLabel': {}
	'live.songPositionText': { current: string; total: string }
	'live.songTitle': {}
	'live.stageLabel': {}
	'live.switchAriaLabel': { number: string }
	'live.tapLabel': {}
	'live.toggleLabel': { id: string; name: string }
	'live.unknownText': {}
	'live.upAriaLabel': {}
	'live.waitingText': {}
	'modifyModal.closeAriaLabel': {}
	'modifyModal.groupPresetsTitle': {}
	'modifyModal.legend.changedLabel': {}
	'modifyModal.legend.stockLabel': {}
	'modifyModal.part.basisTitle': {}
	'modifyModal.part.presetsTitle': {}
	'modifyModal.part.resetLabel': {}
	'modifyModal.part.slidersTitle': {}
	'modifyModal.resetAllLabel': {}
	'modifyModal.title': { name: string }
	'pedalNode.fallbackEffectSubtitle': {}
	'pedalNode.handle.inputAriaLabel': {}
	'pedalNode.handle.outputAriaLabel': {}
	'pedalNode.io.listeningAriaLabel': {}
	'pedalNode.io.liveText': {}
	'pedalNode.io.playingAriaLabel': {}
	'pedalNode.io.unavailableText': {}
	'pedalNode.missingText': {}
	'pedalNode.powerAriaLabel': { title: string }
	'pedalNode.preview.inputLabel': {}
	'pedalNode.preview.outputLabel': {}
	'seekBar.ariaLabel': {}
	'seekBar.valueText': { seconds: string }
	'settings.audio.bufferDefaultLabel': {}
	'settings.audio.bufferPreset128Label': {}
	'settings.audio.bufferPreset256Label': {}
	'settings.audio.bufferPreset32Label': {}
	'settings.audio.bufferPreset512Label': {}
	'settings.audio.bufferPreset64Label': {}
	'settings.audio.bufferSamplesText': { samples: string }
	'settings.audio.bufferSizeNote': {}
	'settings.audio.bufferSizeTitle': {}
	'settings.categories.audioTitle': {}
	'settings.categories.developerTitle': {}
	'settings.categories.updateTitle': {}
	'settings.categories.wifiTitle': {}
	'settings.closeAriaLabel': {}
	'settings.poweroff.confirm.submitLabel': {}
	'settings.poweroff.confirm.text': {}
	'settings.poweroff.confirm.title': {}
	'settings.poweroff.label': {}
	'settings.poweroff.unavailableText': {}
	'settings.sections.audioTitle': {}
	'settings.sections.networkTitle': {}
	'settings.sections.systemTitle': {}
	'settings.title': {}
	'settings.update.availableChipLabel': {}
	'settings.update.rollbackChipLabel': {}
	'settings.wifi.fetchErrorText': { detail: string }
	'settings.wifi.summary.apModeText': {}
	'settings.wifi.summary.connectedText': { ssid: string }
	'settings.wifi.summary.disconnectedText': {}
	'settings.wifi.summary.fetchFailedText': {}
	'settings.wifi.summary.loadingText': {}
	'settings.wifi.summary.unavailableText': {}
	'settings.wifi.summary.unfetchedText': {}
	'switcher.handle.inAriaLabel': {}
	'switcher.handle.outAriaLabel': {}
	'switcher.handle.returnAriaLabel': { index: string }
	'switcher.handle.sendAriaLabel': { index: string }
	'switcher.loop.nameText': { index: string }
	'switcher.loop.returnOpenText': {}
	'switcher.loop.turnOffAriaLabel': { index: string }
	'switcher.loop.turnOnAriaLabel': { index: string }
	'systemOverlay.shuttingDown.text': {}
	'systemOverlay.shuttingDown.title': {}
	'topBar.connection.connectedAriaLabel': {}
	'topBar.connection.connectingAriaLabel': {}
	'topBar.metrics.ampFailuresText': { count: string }
	'topBar.metrics.ariaLabel': {}
	'topBar.metrics.dspText': { pct: string }
	'topBar.metrics.underrunsText': { count: string }
	'topBar.settings.rollbackDotAriaLabel': {}
	'update.checkError.summaryText': {}
	'update.currentVersion.title': {}
	'update.currentVersion.withNameText': { commit: string; name: string }
	'update.detail.cachedWarningText': {}
	'update.detail.installLabel': {}
	'update.detail.sameCommitText': {}
	'update.detail.title': {}
	'update.detail.unavailableText': {}
	'update.masterLabel': {}
	'update.prLabel': { number: string }
	'update.rollback.text': { fromChannel: string; fromCommit: string; toCommit: string }
	'update.rollback.title': {}
	'update.status.failedTitle': {}
	'update.status.installingTitle': {}
	'update.status.rebootingTitle': {}
	'update.versions.availableTitle': {}
	'update.versions.checkingTitle': {}
	'update.versions.emptyTitle': {}
	'update.versions.lastCheckedNote': { time: string }
	'update.versions.latestLabel': {}
	'update.versions.otherBuildLabel': {}
	'update.versions.previousTitle': {}
	'update.versions.refreshAriaLabel': {}
	'update.versions.upToDateTitle': {}
	'wifi.ap.actionFailedText': {}
	'wifi.ap.cancelLabel': {}
	'wifi.ap.cancelRemoteLabel': {}
	'wifi.ap.confirm.submitLabel': {}
	'wifi.ap.confirm.text': {}
	'wifi.ap.confirm.title': {}
	'wifi.ap.guideText': {}
	'wifi.ap.missingCredentialsText': {}
	'wifi.ap.passphraseText': { passphrase: string }
	'wifi.ap.qrAriaLabel': {}
	'wifi.ap.startingText': {}
	'wifi.ap.switchingText': { ssid: string; url: string }
	'wifi.ap.timeoutText': {}
	'wifi.delete.confirm.activeText': { ssid: string }
	'wifi.delete.confirm.submitLabel': {}
	'wifi.delete.confirm.text': { ssid: string }
	'wifi.delete.confirm.title': {}
	'wifi.editLabel': {}
	'wifi.info.deleteLabel': {}
	'wifi.info.ipTitle': {}
	'wifi.info.ipUnsetText': {}
	'wifi.info.reenterPasswordLabel': {}
	'wifi.info.securityOpenText': {}
	'wifi.info.securityTitle': {}
	'wifi.info.signalTitle': {}
	'wifi.info.urlTitle': {}
	'wifi.join.otherTitle': {}
	'wifi.join.passwordHideAriaLabel': {}
	'wifi.join.passwordLabel': {}
	'wifi.join.passwordOptionalLabel': {}
	'wifi.join.passwordShowAriaLabel': {}
	'wifi.join.remoteApWarningText': { url: string }
	'wifi.join.savedHintText': {}
	'wifi.join.ssidLabel': {}
	'wifi.join.submitLabel': {}
	'wifi.lastError.apTitle': {}
	'wifi.lastError.title': { ssid: string }
	'wifi.loadingText': {}
	'wifi.mode.apLabel': {}
	'wifi.mode.ariaLabel': {}
	'wifi.mode.clientLabel': {}
	'wifi.network.connectedAriaLabel': {}
	'wifi.network.connectingLabel': {}
	'wifi.network.detailsAriaLabel': { ssid: string }
	'wifi.network.securedAriaLabel': {}
	'wifi.network.signalAriaLabel': { signal: string }
	'wifi.network.signalUnknownAriaLabel': {}
	'wifi.otherNetworkLabel': {}
	'wifi.poll.disconnectedDuringApText': {}
	'wifi.poll.unreachableText': {}
	'wifi.rescanLabel': {}
	'wifi.saved.connectLabel': {}
	'wifi.saved.connectedSubtitle': {}
	'wifi.saved.deleteLabel': {}
	'wifi.saved.empty': {}
	'wifi.saved.outOfRangeSubtitle': {}
	'wifi.saved.title': {}
	'wifi.sections.mineTitle': {}
	'wifi.sections.othersTitle': {}
	'wifi.unavailableEmpty': {}
}
