package se.jaine;

import javax.swing.Icon;
import javax.swing.JComponent;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.ui.Binder;
import se.conciliate.extensions.ui.Shell;
import se.conciliate.extensions.ui.Sidebar;
import se.conciliate.extensions.ui.SidebarSettings;

/** Docked left sidebar hosting the JAIne chat panel. */
public final class JaineSidebar implements Sidebar {

  public static final String ID = "se.jaine.sidebar";

  private MTStore store;
  private JaineChatPanel panel;
  private volatile Shell shell;
  private volatile Binder binder;
  private volatile se.conciliate.extensions.drawable.DrawableIconFactory iconFactory;

  public void bindIconFactory(se.conciliate.extensions.drawable.DrawableIconFactory factory) {
    this.iconFactory = factory;
    if (panel != null) panel.setIconFactory(factory);
  }

  public void unbindIconFactory(se.conciliate.extensions.drawable.DrawableIconFactory factory) {
    if (this.iconFactory == factory) this.iconFactory = null;
    if (panel != null) panel.setIconFactory(this.iconFactory);
  }

  public void bindShell(Shell shell) {
    this.shell = shell;
    if (panel != null) panel.setUiServices(this.shell, binder);
  }

  public void unbindShell(Shell shell) {
    if (this.shell == shell) this.shell = null;
    if (panel != null) panel.setUiServices(this.shell, binder);
  }

  public void bindBinder(Binder binder) {
    this.binder = binder;
    if (panel != null) panel.setUiServices(shell, this.binder);
  }

  public void unbindBinder(Binder binder) {
    if (this.binder == binder) this.binder = null;
    if (panel != null) panel.setUiServices(shell, this.binder);
  }

  public void bindStore(MTStore store) {
    this.store = store;
  }

  public void unbindStore(MTStore store) {
    if (this.store == store) {
      if (panel != null) {
        panel.dispose();
        panel = null;
      }
      this.store = null;
    }
  }

  @Override
  public String getID() {
    return ID;
  }

  @Override
  public String getTitle() {
    return "JAIne";
  }

  @Override
  public Icon getIcon() {
    return new JaineIcon(32);
  }

  @Override
  public Icon getMediumIcon() {
    return new JaineIcon(24);
  }

  @Override
  public Icon getSmallIcon() {
    return new JaineIcon(16);
  }

  @Override
  public JComponent getContent() {
    if (panel == null) {
      panel = new JaineChatPanel(store);
      panel.setUiServices(shell, binder);
      panel.setIconFactory(iconFactory);
    }
    return panel;
  }

  @Override
  public SidebarSettings getSettings() {
    return null;
  }

  @Override
  public void dispose() {
    if (panel != null) {
      panel.dispose();
      panel = null;
    }
  }
}
