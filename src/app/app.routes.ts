import { Routes } from "@angular/router";
import { WelcomeComponent } from "./ft/welcome/welcome.component";
import { BrowseCategoriesComponent, BrowseItemsComponent, EventsListComponent, HiddenListComponent } from "./ft/browse/browse";
import { HomeListComponent } from "./ft/home/home-list.component";
import { CustomSourceComponent } from "./ft/more/custom-source.component";
import { HiddenCategoriesComponent } from "./ft/more/hidden-categories.component";
import { HistoryListComponent } from "./ft/more/history-list.component";
import { RestreamPageComponent } from "./ft/more/restream-page.component";
import { SelectListComponent } from "./ft/more/select-list.component";
import { SettingsViewComponent } from "./ft/settings/settings-view.component";
import { SetupViewComponent } from "./ft/setup/setup-view.component";
import { ShellComponent } from "./ft/shell/shell.component";
import { HomeComponent } from "./home/home.component";
import { SettingsComponent } from "./settings/settings.component";
import { SetupComponent } from "./setup/setup.component";

export const routes: Routes = [
  { path: "setup", component: SetupViewComponent },
  { path: "settings", component: SettingsViewComponent },
  // The classic interface: what has not been rebuilt lives here.
  { path: "legacy/setup", component: SetupComponent },
  { path: "legacy/settings", component: SettingsComponent },
  { path: "legacy", component: HomeComponent },
  // Developer page for the design tokens and spartan/ui setup; not linked from the app.
  { path: "welcome", component: WelcomeComponent },
  {
    path: "ui-kit",
    loadComponent: () => import("./ui-kit/ui-kit.component").then((m) => m.UiKitComponent),
  },
  // The interface: one column, the search line, and a list beneath it.
  {
    path: "",
    component: ShellComponent,
    children: [
      { path: "", pathMatch: "full", component: HomeListComponent },
      { path: "browse/:kind", component: BrowseCategoriesComponent },
      { path: "browse/:kind/:cat", component: BrowseItemsComponent },
      { path: "browse/:kind/:cat/select", component: SelectListComponent },
      { path: "hidden", component: HiddenListComponent },
      { path: "events", component: EventsListComponent },
      { path: "history", component: HistoryListComponent },
      { path: "hidden-categories", component: HiddenCategoriesComponent },
      { path: "restream/:id", component: RestreamPageComponent },
      { path: "custom/:source", component: CustomSourceComponent },
    ],
  },
  { path: "**", redirectTo: "" },
];
