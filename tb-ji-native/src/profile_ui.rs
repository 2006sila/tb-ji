use std::{path::PathBuf, sync::mpsc, thread};

use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, WM_APP,
};

use crate::{profile_backup, window, Pet};

pub(super) const READY: u32 = WM_APP + 33;

enum Outcome {
    Exported,
    Inspected(profile_backup::PreparedRestore),
    Restored,
}

pub(super) struct Job {
    receiver: mpsc::Receiver<Result<Outcome, String>>,
    worker: Option<thread::JoinHandle<()>>,
    pub(super) committing: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                eprintln!("配置备份线程异常结束");
            }
        }
    }
}

impl Pet {
    fn report_profile_job(&mut self, message: String) {
        self.system_status = Some(message);
        self.refresh_system();
    }

    fn launch_profile_job(
        &mut self,
        committing: bool,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let hwnd = self.hwnd as usize;
        match thread::Builder::new()
            .name("tbji-profile".into())
            .spawn(move || {
                let result = work();
                if sender.send(result).is_ok() {
                    unsafe { PostMessageW(hwnd as _, READY, 0, 0) };
                }
            }) {
            Ok(worker) => {
                self.profile_job = Some(Job {
                    receiver,
                    worker: Some(worker),
                    committing,
                })
            }
            Err(error) => self.report_profile_job(format!("无法启动配置备份任务：{error}")),
        }
        self.refresh_system();
    }

    pub(super) fn start_profile_job(&mut self, path: PathBuf, export: bool) {
        if self.profile_job.is_some() {
            return;
        }
        if self.media.import_in_progress()
            || self.media.action_importing
            || self.action_ui.pack_busy()
        {
            self.report_profile_job("请等素材或动作包操作完成后重试。".into());
            return;
        }
        if export {
            self.update_companion(std::time::Instant::now());
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tbjprofile"))
            {
                self.report_profile_job("备份文件扩展名应为 .tbjprofile。".into());
                return;
            }
            let assets = self.store.asset_dir();
            let actions = self.store.action_dir();
            let settings = self.store.settings.clone();
            self.report_profile_job("正在备份配置…".into());
            self.launch_profile_job(false, move || {
                profile_backup::export(&path, &settings, &assets, &actions)?;
                Ok(Outcome::Exported)
            });
        } else {
            self.report_profile_job("正在读取备份内容…".into());
            self.launch_profile_job(false, move || {
                profile_backup::inspect(&path).map(Outcome::Inspected)
            });
        }
    }

    pub(super) fn receive_profile_job(&mut self) {
        let Some(job) = &self.profile_job else { return };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("配置备份任务提前结束。".into()),
        };
        self.profile_job = None;
        match result {
            Ok(Outcome::Exported) => {
                self.report_profile_job("已备份配置、动作和自定义素材。".into())
            }
            Ok(Outcome::Inspected(prepared)) => self.confirm_profile_restore(prepared),
            Ok(Outcome::Restored) => {
                self.profile_restored = true;
                return;
            }
            Err(error) => self.report_profile_job(format!("配置备份操作失败：{error}")),
        }
        self.refresh_close_hint();
    }

    fn confirm_profile_restore(&mut self, prepared: profile_backup::PreparedRestore) {
        let owner = self
            .panel
            .as_ref()
            .expect("profile jobs keep settings open")
            .hwnd;
        let title = window::wide("恢复 TB 姬配置");
        let text = window::wide(&format!(
            "{}\n\n恢复会替换当前设置和素材，包括陪伴中心的称呼、生日、纪念记录和统计。旧备份中缺少的项目会恢复默认值。\n当前设置将另存为备份，恢复后 TB 姬会自动重启。继续吗？",
            prepared.summary().chinese(),
        ));
        let reply = unsafe {
            MessageBoxW(
                owner,
                text.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            )
        };
        if reply != IDYES {
            self.report_profile_job("已取消恢复配置。".into());
            return;
        }
        if let Err(error) = self.save_with_companion_time() {
            self.report_profile_job(format!("保存当前配置失败：{error}"));
            return;
        }
        let settings = self.store.path().to_owned();
        let assets = self.store.asset_dir();
        let actions = self.store.action_dir();
        let manifest = self.manifest.clone();
        self.report_profile_job("正在恢复配置…".into());
        self.launch_profile_job(true, move || {
            prepared.apply(&settings, &assets, &actions, &manifest)?;
            Ok(Outcome::Restored)
        });
    }
}
