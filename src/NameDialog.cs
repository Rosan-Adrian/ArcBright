using System;
using System.Drawing;
using System.Windows.Forms;

namespace ArcBright
{
    // Asks for a profile name. problem() returns why a name cannot be used, note() a remark that still lets it through.
    internal sealed class NameDialog : Form
    {
        private static readonly Color Red = Color.FromArgb(207, 34, 46);
        private static readonly Color Amber = Color.FromArgb(154, 103, 0);

        private readonly TextBox txtName = new TextBox();
        private readonly Label lblRemark = new Label();
        private readonly Button btnOk = new Button();
        private readonly Button btnCancel = new Button();
        private readonly Func<string, string> problem;
        private readonly Func<string, string> note;

        public NameDialog(string title, string okText, string name, Func<string, string> problem, Func<string, string> note, float scale)
        {
            this.problem = problem;
            this.note = note;
            Func<int, int> S = pixels => (int)Math.Round(pixels * scale);

            Text = title;
            Font = new Font("Segoe UI", 9f);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            BackColor = Color.White;
            AutoSize = true;
            AutoSizeMode = AutoSizeMode.GrowAndShrink;

            var root = new TableLayoutPanel
            {
                AutoSize = true,
                AutoSizeMode = AutoSizeMode.GrowAndShrink,
                ColumnCount = 1,
                Padding = new Padding(S(16), S(12), S(16), S(12)),
            };
            Controls.Add(root);

            root.Controls.Add(new Label
            {
                AutoSize = true,
                Text = Lang.T("Name:", "Nume:"),
                Margin = new Padding(0, 0, 0, S(4)),
            });

            txtName.Width = S(280);
            txtName.MaxLength = Profiles.MaxNameLength;
            txtName.Text = name ?? "";
            txtName.Margin = new Padding(0);
            txtName.TextChanged += (s, e) => UpdateState();
            root.Controls.Add(txtName);

            lblRemark.AutoSize = true;
            lblRemark.MaximumSize = new Size(S(280), 0);
            lblRemark.MinimumSize = new Size(0, Font.Height);
            lblRemark.Margin = new Padding(0, S(4), 0, S(10));
            root.Controls.Add(lblRemark);

            var buttons = new FlowLayoutPanel
            {
                AutoSize = true,
                AutoSizeMode = AutoSizeMode.GrowAndShrink,
                WrapContents = false,
                FlowDirection = FlowDirection.RightToLeft,
                Anchor = AnchorStyles.Right,
                Margin = new Padding(0),
            };
            btnCancel.Text = Lang.T("Cancel", "Anulează");
            btnCancel.AutoSize = true;
            btnCancel.DialogResult = DialogResult.Cancel;
            btnCancel.Margin = new Padding(S(6), 0, 0, 0);
            btnOk.Text = okText;
            btnOk.AutoSize = true;
            btnOk.DialogResult = DialogResult.OK;
            btnOk.Margin = new Padding(0);
            buttons.Controls.Add(btnCancel);
            buttons.Controls.Add(btnOk);
            root.Controls.Add(buttons);

            AcceptButton = btnOk;
            CancelButton = btnCancel;
            UpdateState();
        }

        public string ProfileName
        {
            get { return Profiles.CleanName(txtName.Text); }
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            txtName.Focus();
            txtName.SelectAll();
        }

        private void UpdateState()
        {
            string name = ProfileName;
            string stop = name.Length > 0 && problem != null ? problem(name) : null;
            string remark = stop ?? (name.Length > 0 && note != null ? note(name) : null);
            lblRemark.Text = remark ?? "";
            lblRemark.ForeColor = stop != null ? Red : Amber;
            btnOk.Enabled = name.Length > 0 && stop == null;
        }
    }
}
